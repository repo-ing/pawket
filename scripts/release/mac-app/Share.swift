import AppKit

/// Pawket in the share menu. Takes the first link or text that was shared
/// and hands it to the app as pawket://save?url=…, which the app reads with
/// `Links.fromSchemeLink`. There is nothing to show, so it closes at once.
@objc(ShareViewController)
final class ShareViewController: NSViewController {
    private static let types = ["public.url", "public.plain-text"]

    override func loadView() { view = NSView(frame: .zero) }

    override func viewDidLoad() {
        super.viewDidLoad()
        let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? [])
            .flatMap { $0.attachments ?? [] }
        let found = Self.types.lazy.compactMap { type in
            providers.first { $0.hasItemConformingToTypeIdentifier(type) }.map { ($0, type) }
        }.first
        guard let (provider, type) = found else { return finish() }
        provider.loadItem(forTypeIdentifier: type, options: nil) { item, _ in
            let text = (item as? URL)?.absoluteString ?? (item as? String)
                ?? (item as? Data).flatMap { String(data: $0, encoding: .utf8) }
            DispatchQueue.main.async { self.hand(text) }
        }
    }

    private func hand(_ text: String?) {
        guard let text, let link = Self.saveLink(text) else { return finish() }
        // Finish only once macOS has opened the link: finishing first ends
        // this process and cancels the open.
        NSWorkspace.shared.open(link, configuration: NSWorkspace.OpenConfiguration()) { _, _ in
            DispatchQueue.main.async { self.finish() }
        }
    }

    private func finish() { extensionContext?.completeRequest(returningItems: nil) }

    static func saveLink(_ text: String) -> URL? {
        var parts = URLComponents()
        parts.scheme = "pawket"
        parts.host = "save"
        parts.queryItems = [URLQueryItem(name: "url", value: text)]
        return parts.url
    }
}
