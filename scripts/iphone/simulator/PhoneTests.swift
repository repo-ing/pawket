// Uses Pawket's phone page the way a person does, on a simulated iPhone: in
// Safari, on the Home Screen, in Shortcuts and in Photos. `run.sh` starts
// Pawket, copies the link, and runs these one at a time.
import Vision
import XCTest

final class PhoneTests: XCTestCase {
    private let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
    private let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    private let shortcuts = XCUIApplication(bundleIdentifier: "com.apple.shortcuts")
    private let files = XCUIApplication(bundleIdentifier: "com.apple.DocumentsApp")
    private let photos = XCUIApplication(bundleIdentifier: "com.apple.mobileslideshow")
    private var shots = 0

    private struct Stuck: Error {}

    override func setUp() {
        continueAfterFailure = false
    }

    // MARK: - What people do

    func testSaveVideo() throws {
        try save("Save video", ends: "Put it in your Photos")
        XCTAssertTrue(any(safari, "Skip these steps next time").exists, "the shortcut is offered after the first video")
    }

    func testSaveSong() throws {
        try save("Save song", ends: "Play your song")
    }

    /// The text size changes while the page is open. `run.sh` does that after
    /// a minute.
    func testTextChanges() throws {
        try open()
        let paste = safari.webViews.buttons["Paste"]
        try need(paste, "the Paste button")
        sleep(3)
        note("before: \(Int(paste.frame.height)) high")
        shot("before")
        XCUIDevice.shared.press(.home)
        sleep(75)
        safari.activate()
        sleep(8)
        shot("back")
        note("back on the page: \(Int(paste.frame.height)) high")
        let height = paste.frame.height
        XCUIDevice.shared.system.open(URL(string: setting("PROBE"))!)
        let line = safari.webViews.staticTexts.matching(NSPredicate(format: "label CONTAINS '5s html='")).firstMatch
        if line.waitForExistence(timeout: 60) { note(line.label) }
        shot("probe")
        XCTAssertGreaterThan(height, 70, "the button grew with the text")
    }

    /// Run with the phone's text at its largest.
    func testBigText() throws {
        try open()
        let paste = safari.webViews.buttons["Paste"]
        try need(paste, "the Paste button")
        sleep(8)
        shot("big-paste")
        tree(safari, "big")
        let window = safari.windows.firstMatch.frame
        note("Paste is at \(paste.frame), in a window of \(window.size)")
        XCTAssertTrue(paste.isHittable, "the main button is on the screen")
        XCTAssertGreaterThan(paste.frame.height, 70, "the button grew with the text")
        XCTAssertLessThanOrEqual(paste.frame.maxX, window.maxX, "nothing sticks out")
        try pasteLink()
        try need(safari.webViews.buttons["Save song"], "the choice")
        shot("big-choose")
    }

    /// The cat on the Home Screen opens a page that still knows this phone.
    func testHomeScreenIcon() throws {
        try open()
        try share()
        let add = any(safari, "Add to Home Screen")
        try reveal(add, in: safari)
        shot("home-share")
        add.tap()
        let confirm = safari.buttons["Add"]
        try need(confirm, "Add")
        for _ in 0 ..< 20 where !confirm.isEnabled { sleep(1) }
        shot("home-add")
        confirm.tap()
        let icon = springboard.icons["Pawket"]
        try need(icon, "the icon", 20)
        shot("home-icon")
        if !icon.isHittable { springboard.swipeLeft() }
        icon.tap()
        sleep(6)
        shot("home-opened")
        let web = XCUIApplication(bundleIdentifier: "com.apple.webapp")
        let opened = web.state == .runningForeground ? web : safari
        note("opened in \(opened === web ? "its own window" : "Safari")")
        if any(opened, "Connect this phone").exists { return try stuck("the icon forgot this phone") }
        try need(any(opened, "Paste your link"), "the page behind the icon")
    }

    /// Get the shortcut as the page says, then share a link to it.
    func testShortcut() throws {
        try open()
        let fold = any(safari, "Add Pawket to your Share button")
        try reveal(fold, in: safari)
        fold.tap()
        let get = safari.webViews.links["Get the shortcut"]
        try reveal(get, in: safari)
        shot("shortcut-get")
        get.tap()
        try need(safari.buttons["Download"], "the question")
        shot("shortcut-ask")
        safari.buttons["Download"].tap()
        sleep(4)

        files.launch()
        sleep(4)
        shot("shortcut-files")
        for place in ["Browse", "On My iPhone", "Downloads"] {
            let row = files.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@ AND elementType != %d", place, XCUIElement.ElementType.image.rawValue)).firstMatch
            guard row.waitForExistence(timeout: 4) else { continue }
            row.tap()
            sleep(2)
            shot("shortcut-files-\(place.lowercased().replacingOccurrences(of: " ", with: "-"))")
        }
        let file = files.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Pawket'")).firstMatch
        try need(file, "the shortcut in Files", 10, in: files)
        shot("shortcut-downloads")
        file.tap()
        sleep(6)
        shot("shortcut-opened")
        try need(any(shortcuts, "Set Up Shortcut", "Add Shortcut"), "Shortcuts asking to add it", 20, in: shortcuts)
        any(shortcuts, "Set Up Shortcut", "Add Shortcut").tap()
        sleep(2)
        shot("shortcut-code")
        let code = shortcuts.descendants(matching: .any).matching(NSPredicate(format: "elementType IN %@", [XCUIElement.ElementType.textField.rawValue, XCUIElement.ElementType.textView.rawValue])).firstMatch
        try need(code, "the box for the code", 10, in: shortcuts)
        code.tap()
        code.press(forDuration: 1.2)
        try need(menu(shortcuts, "Paste"), "Paste", 6, in: shortcuts)
        menu(shortcuts, "Paste").tap()
        sleep(1)
        shot("shortcut-pasted")
        tree(shortcuts, "keyboard")
        note("Add Shortcut can be pressed with the keyboard up: \(shortcuts.buttons["Add Shortcut"].isHittable)")
        let keys = shortcuts.keyboards.firstMatch.frame
        let corner = CGPoint(x: keys.maxX - 40, y: keys.minY - 84)
        if let close = shortcuts.buttons.allElementsBoundByIndex.first(where: { $0.frame.contains(corner) }) {
            note("closed the keyboard with '\(close.label)'")
            close.tap()
        } else {
            tap(corner)
        }
        sleep(2)
        shot("shortcut-closed")
        try need(shortcuts.buttons["Add Shortcut"], "Add Shortcut", 5, in: shortcuts)
        shortcuts.buttons["Add Shortcut"].tap()
        sleep(5)
        shot("shortcut-added")
        tree(shortcuts, "added")

        // Any page with a link will do; this one is the video itself.
        XCUIDevice.shared.system.open(URL(string: setting("CLIP"))!)
        sleep(6)
        try share()
        let pawket = any(safari, "Pawket")
        try reveal(pawket, in: safari)
        shot("share-pawket")
        pawket.tap()
        answer("share")
        shot("share-end")
        photos.launch()
        sleep(5)
        shot("photos")
    }

    /// Shorter ways to the shortcut: which of them does an iPhone take?
    func testImportLinks() throws {
        for name in ["add near", "add far", "callback near", "callback far"] {
            try follow(name)
            sleep(12)
            shot(name.replacingOccurrences(of: " ", with: "-"))
            note("\(name): \(words())")
            shortcuts.terminate()
            safari.terminate()
        }
        let file = setting("PROBE").replacingOccurrences(of: "probe.html", with: "Pawket.shortcut")
        for type in ["application/x-apple-shortcut", "application/octet-stream", "application/x-plist"] {
            XCUIDevice.shared.system.open(URL(string: file + "?type=" + type)!)
            sleep(12)
            shot("inline-" + type.replacingOccurrences(of: "/", with: "-"))
            note("inline \(type): \(words())")
            safari.terminate()
        }
    }

    /// The shortcut, started by a link on a page instead of the Share button.
    func testRunLink() throws {
        try follow("run it")
        answer("run")
        shot("run-end")
        photos.launch()
        sleep(6)
        shot("run-photos")
    }

    /// Tap a link of the probe page, and Open if Safari asks.
    private func follow(_ name: String) throws {
        let clip = setting("CLIP").addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
        XCUIDevice.shared.system.open(URL(string: setting("PROBE") + "?clip=" + clip)!)
        try welcome()
        let link = safari.webViews.links[name]
        try need(link, name, 60)
        link.tap()
        sleep(3)
        shot("asks")
        note("after tapping \(name): \(words())")
        if let open = read().last(where: { $0.word == "Open" }) { tap(open.place) }
    }

    private func words() -> String {
        read().map(\.word).joined(separator: " | ")
    }

    /// Say yes to whatever the shortcut asks, until it says it is done.
    private func answer(_ name: String) {
        var pressed: [String] = []
        for turn in 0 ..< 45 {
            sleep(1)
            let words = read()
            if words.contains(where: { $0.word.contains("Saved to Photos") }) { pressed.append("saved"); break }
            let answers = ["Video", "Always Allow", "Allow", "Allow Once", "Allow Full Access", "Allow Access to All Photos", "OK"]
            guard let answer = answers.lazy.compactMap({ answer in words.first { $0.word == answer } }).first else {
                if turn % 15 == 14 { shot("\(name)-wait") }
                continue
            }
            pressed.append(answer.word)
            shot("\(name)-\(answer.word.lowercased().replacingOccurrences(of: " ", with: "-"))")
            tap(answer.place)
        }
        note("answered: \(pressed.joined(separator: ", "))")
    }

    // MARK: - The page

    private func open() throws {
        XCUIDevice.shared.system.open(URL(string: setting("LINK"))!)
        try welcome()
        try need(any(safari, "Paste your link"), "the page", 120)
    }

    /// What a new iPhone's Safari shows first.
    private func welcome() throws {
        for _ in 0 ..< 3 {
            guard safari.buttons["Continue"].waitForExistence(timeout: 3) else { return }
            shot("welcome")
            safari.buttons["Continue"].tap()
        }
    }

    private func pasteLink() throws {
        let button = safari.webViews.buttons["Paste"]
        try need(button, "the Paste button")
        XCTAssertTrue(button.isHittable, "Paste is on the screen without scrolling")
        let place = button.frame
        button.tap()
        try tapSmallPaste(besides: place)
    }

    /// Safari's page waits for the answer to this, and with it everything that
    /// asks Safari what is on the screen. So it is found by looking.
    private func tapSmallPaste(besides button: CGRect) throws {
        for _ in 0 ..< 6 {
            sleep(1)
            guard let place = read().first(where: { $0.word == "Paste" && !button.contains($0.place) })?.place else { continue }
            shot("bubble")
            tap(place)
            return
        }
        try stuck("no small Paste on the screen")
    }

    private func tap(_ place: CGPoint) {
        springboard.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: place.x, dy: place.y)).tap()
    }

    /// The words on the screen and where they stand, in points.
    private func read() -> [(word: String, place: CGPoint)] {
        let picture = XCUIScreen.main.screenshot().image
        guard let image = picture.cgImage else { return [] }
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = false
        do { try VNImageRequestHandler(cgImage: image).perform([request]) } catch { note("can't read the screen: \(error)") }
        return (request.results ?? []).compactMap { found in
            guard let word = found.topCandidates(1).first?.string else { return nil }
            return (word, CGPoint(x: found.boundingBox.midX * picture.size.width, y: (1 - found.boundingBox.midY) * picture.size.height))
        }
    }

    private func save(_ choice: String, ends title: String) throws {
        try open()
        shot("paste")
        try pasteLink()
        let button = safari.webViews.buttons[choice]
        try need(button, choice, 30)
        shot("choose")
        button.tap()
        try need(safari.buttons["Download"], "the question", 60)
        shot("ask")
        safari.buttons["Download"].tap()
        try need(any(safari, title), title, 20)
        sleep(8)
        shot("find")
    }

    // MARK: - Safari and the rest of the phone

    private func share() throws {
        let direct = safari.buttons["ShareButton"]
        if !direct.waitForExistence(timeout: 3) {
            tree(safari, "safari")
            let more = any(safari, "More", "MoreMenuButton", "PageFormatMenuButton", "Page Menu", "Page menu")
            try need(more, "Safari's menu", 5)
            more.tap()
            sleep(1)
            shot("menu")
            tree(safari, "menu")
        }
        let button = direct.exists ? direct : any(safari, "Share", "Share…")
        try need(button, "Share", 5)
        button.tap()
        sleep(3)
    }

    /// By its words or its name, whatever kind of thing it is.
    private func any(_ app: XCUIApplication, _ words: String...) -> XCUIElement {
        app.descendants(matching: .any).matching(NSPredicate(format: "label IN %@ OR identifier IN %@", words, words)).firstMatch
    }

    /// The small menu over a text box. The page has a button of the same name.
    private func menu(_ app: XCUIApplication, _ word: String) -> XCUIElement {
        let item = app.menuItems[word]
        if item.waitForExistence(timeout: 4) { return item }
        let mine = app.webViews.buttons.matching(identifier: word).allElementsBoundByIndex.map(\.frame)
        for other in app.descendants(matching: .any).matching(NSPredicate(format: "label == %@", word)).allElementsBoundByIndex where !mine.contains(where: { $0.contains(other.frame) }) {
            return other
        }
        return item
    }

    private func reveal(_ element: XCUIElement, in app: XCUIApplication) throws {
        for _ in 0 ..< 8 {
            if element.exists && element.isHittable { return }
            app.swipeUp(velocity: .slow)
        }
        try need(element, "what to scroll to", 2, in: app)
    }

    // MARK: - Notes for whoever reads the run

    private func setting(_ name: String) -> String {
        ProcessInfo.processInfo.environment["PAWKET_\(name)"] ?? ""
    }

    private var folder: URL { URL(fileURLWithPath: setting("SHOTS")) }
    private var test: String { name.components(separatedBy: "test").last?.trimmingCharacters(in: CharacterSet(charactersIn: "]")) ?? "" }

    private func shot(_ name: String) {
        shots += 1
        let file = folder.appendingPathComponent(String(format: "%@-%02d-%@.png", test, shots, name))
        try? XCUIScreen.main.screenshot().pngRepresentation.write(to: file)
    }

    /// Everything on the screen, in words.
    private func tree(_ app: XCUIApplication, _ name: String) {
        try? app.debugDescription.write(to: folder.appendingPathComponent("\(test)-\(shots)-\(name).txt"), atomically: true, encoding: .utf8)
    }

    private func note(_ words: String) {
        print("NOTE: \(words)")
    }

    private func need(_ element: XCUIElement, _ what: String, _ seconds: TimeInterval = 15, in app: XCUIApplication? = nil) throws {
        if element.waitForExistence(timeout: seconds) { return }
        tree(app ?? safari, "stuck")
        tree(springboard, "stuck-springboard")
        try stuck("no sign of \(what)")
    }

    private func stuck(_ why: String) throws {
        shot("stuck")
        XCTFail(why)
        throw Stuck()
    }
}
