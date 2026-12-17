import Foundation

/// Text handed to Pawket from outside: the clipboard, a Services request or
/// a pawket:// link. The page finds the exact link; this only decides whether
/// there is one worth opening the page for, and builds the page address.
enum Links {
    /// Longest text passed on to the page.
    static let maxText = 4096

    /// Whether `text` holds a web link at all.
    static func hasLink(_ text: String) -> Bool {
        let lower = text.lowercased()
        return ["https://", "http://"].contains { scheme in
            guard let range = lower.range(of: scheme) else { return false }
            return range.upperBound < lower.endIndex
        }
    }

    /// The page address that hands `text` to Pawket, or nil when there is no
    /// link in it. Only Pawket's own loopback page is ever opened.
    static func pageAddress(base: URL, text: String) -> URL? {
        guard hasLink(text), base.scheme == "http", base.host == "127.0.0.1" else { return nil }
        var parts = URLComponents(url: base, resolvingAgainstBaseURL: false)
        parts?.path = "/"
        parts?.queryItems = [URLQueryItem(name: "text", value: String(text.prefix(maxText)))]
        return parts?.url
    }

    /// The text a pawket://save?url=… (or ?text=…) link carries.
    static func fromSchemeLink(_ link: URL) -> String? {
        guard link.scheme?.lowercased() == "pawket", link.host?.lowercased() == "save",
              let items = URLComponents(url: link, resolvingAgainstBaseURL: false)?.queryItems
        else { return nil }
        let text = ["url", "text"].compactMap { name in items.first { $0.name == name }?.value }
            .joined(separator: " ")
        return hasLink(text) ? text : nil
    }
}
