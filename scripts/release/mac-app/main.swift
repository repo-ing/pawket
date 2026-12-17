import AppKit
import Carbon.HIToolbox

final class Launcher: NSObject, NSApplicationDelegate {
    let engine = Process()
    let pipe = Pipe()
    var page: URL?
    var quitting = false
    var pending = Data()
    /// Links that arrived before the engine was ready.
    var waiting: [String] = []
    var hotKey: EventHotKeyRef?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let menu = NSMenu()
        let submenu = NSMenu()
        let copied = submenu.addItem(withTitle: "Save Copied Link", action: #selector(saveCopiedLink), keyEquivalent: "p")
        copied.keyEquivalentModifierMask = [.control, .option]
        copied.target = self
        submenu.addItem(.separator())
        submenu.addItem(withTitle: "Quit Pawket", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let item = NSMenuItem()
        item.submenu = submenu
        menu.addItem(item)
        NSApp.mainMenu = menu

        NSApp.servicesProvider = self
        registerHotKey()

        let root = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers")
        let data = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Pawket/Downloads")
        engine.executableURL = root.appendingPathComponent("pawket")
        engine.arguments = ["serve", "--port", "0", "--output", data.path]
        var env = ProcessInfo.processInfo.environment
        env["PATH"] = root.path + ":" + (env["PATH"] ?? "/usr/bin:/bin")
        engine.environment = env
        engine.standardError = pipe
        pipe.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let chunk = handle.availableData
            if chunk.isEmpty { handle.readabilityHandler = nil; return }
            DispatchQueue.main.async { self?.read(chunk) }
        }
        engine.terminationHandler = { [weak self] _ in
            DispatchQueue.main.async { if self?.quitting == false { self?.failed("The download engine stopped. Open Pawket again to restart it.") } }
        }
        do { try engine.run() } catch { failed(error.localizedDescription) }
    }

    func read(_ chunk: Data) {
        pending.append(chunk)
        while let newline = pending.firstIndex(of: 10) {
            let line = String(decoding: pending[..<newline], as: UTF8.self)
            pending.removeSubrange(...newline)
            let prefix = "Pawket is ready at "
            if line.hasPrefix(prefix), let url = URL(string: String(line.dropFirst(prefix.count))),
               url.scheme == "http", url.host == "127.0.0.1", url.port != nil {
                page = url
                if waiting.isEmpty {
                    NSWorkspace.shared.open(url)
                } else {
                    waiting.forEach(open)
                    waiting.removeAll()
                }
            }
        }
    }

    /// Hand text with a link in it to the page, now or once it is ready.
    func open(_ text: String) {
        guard Links.hasLink(text) else { NSSound.beep(); return }
        guard let page = page else { waiting.append(text); return }
        if let address = Links.pageAddress(base: page, text: text) {
            NSWorkspace.shared.open(address)
        }
    }

    /// ⌃⌥P anywhere, or the menu item: the clipboard is read only now,
    /// because the person asked.
    @objc func saveCopiedLink() {
        let board = NSPasteboard.general
        let text = board.string(forType: .URL) ?? board.string(forType: .string) ?? ""
        open(text)
    }

    /// Services ▸ Save with Pawket, on selected text or a link in any app.
    @objc func saveLink(_ board: NSPasteboard, userData: String?, error: AutoreleasingUnsafeMutablePointer<NSString>) {
        let text = board.string(forType: .URL) ?? board.string(forType: .string) ?? ""
        guard Links.hasLink(text) else {
            error.pointee = "There’s no link in that selection." as NSString
            return
        }
        open(text)
    }

    /// pawket://save?url=… from a Shortcut, a share sheet action or a page.
    func application(_ application: NSApplication, open urls: [URL]) {
        urls.compactMap(Links.fromSchemeLink).forEach(open)
    }

    func registerHotKey() {
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let handler: EventHandlerUPP = { _, _, context in
            guard let context = context else { return noErr }
            let launcher = Unmanaged<Launcher>.fromOpaque(context).takeUnretainedValue()
            DispatchQueue.main.async { launcher.saveCopiedLink() }
            return noErr
        }
        InstallEventHandler(GetApplicationEventTarget(), handler, 1, &type,
                            Unmanaged.passUnretained(self).toOpaque(), nil)
        let id = EventHotKeyID(signature: OSType(0x50574B54), id: 1) // "PWKT"
        // Another app may already own ⌃⌥P; the menu item still works then.
        RegisterEventHotKey(UInt32(kVK_ANSI_P), UInt32(controlKey | optionKey), id,
                            GetApplicationEventTarget(), 0, &hotKey)
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if let page = page { NSWorkspace.shared.open(page) }
        return true
    }

    func failed(_ message: String) {
        let alert = NSAlert()
        alert.messageText = "Pawket couldn’t start"
        alert.informativeText = message
        alert.runModal()
        NSApp.terminate(nil)
    }

    func applicationWillTerminate(_ notification: Notification) {
        quitting = true
        if let hotKey = hotKey { UnregisterEventHotKey(hotKey) }
        if engine.isRunning { engine.terminate() }
    }
}

let launcher = Launcher()
let application = NSApplication.shared
application.setActivationPolicy(.regular)
application.delegate = launcher
application.run()
