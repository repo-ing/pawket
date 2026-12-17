import Foundation

/// Text handed to Pawket from outside: the clipboard, a Services request or
/// a pawket:// link. Only the first web link in it goes on to the page, so
/// the rest of what was copied never reaches the browser's address bar or
/// history. The page trims the link exactly (see intake.rs).
enum Links {
    /// Longest link passed on, as on the page.
    static let maxLink = 2048
    /// Characters a link never holds unencoded, which surround links in
    /// Markdown and HTML.
    static let separators = Set<Character>(["<", ">", "\"", "[", "]", "`"])
    /// Characters before http that make it part of a longer address.
    static let joined = Set<Character>(["=", "/", "?", "&", "%", "#", "+", "-", ".", "_", "~"])
    /// Only these stay unencoded in the page address, so `+`, `&` and `#`
    /// in a link come through unchanged.
    static let unreserved = CharacterSet(charactersIn:
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")

    /// The first web link in `text`, or nil.
    static func firstLink(in text: String) -> String? {
        let words = text.split { $0.isWhitespace || separators.contains($0) }
        for word in words {
            if let link = link(from: Substring(word)) { return link }
        }
        return nil
    }

    private static func link(from word: Substring) -> String? {
        let lower = word.lowercased()
        let starts = ["https://", "http://"].compactMap { lower.range(of: $0)?.lowerBound }
        guard let start = starts.min() else { return nil }
        let offset = lower.distance(from: lower.startIndex, to: start)
        if offset > 0 {
            let before = word[word.index(word.startIndex, offsetBy: offset - 1)]
            if before.isASCII && (before.isLetter || before.isNumber) || joined.contains(before) {
                return nil
            }
        }
        let link = String(word.dropFirst(offset))
        let schemeLength = link.lowercased().hasPrefix("https://") ? 8 : 7
        guard link.count > schemeLength, link.count <= maxLink else { return nil }
        return link
    }

    /// The page address that hands the first link in `text` to Pawket, or
    /// nil when there is none. Only Pawket's own loopback page is opened.
    static func pageAddress(base: URL, text: String) -> URL? {
        guard base.scheme == "http", base.host == "127.0.0.1", let port = base.port,
              let link = firstLink(in: text),
              let value = link.addingPercentEncoding(withAllowedCharacters: unreserved)
        else { return nil }
        return URL(string: "http://127.0.0.1:\(port)/?url=\(value)")
    }

    /// The link a pawket://save?url=… (or ?text=…) link carries.
    static func fromSchemeLink(_ link: URL) -> String? {
        guard link.scheme?.lowercased() == "pawket", link.host?.lowercased() == "save",
              let items = URLComponents(url: link, resolvingAgainstBaseURL: false)?.queryItems
        else { return nil }
        let text = ["url", "text"].compactMap { name in items.first { $0.name == name }?.value }
            .joined(separator: " ")
        return firstLink(in: text)
    }
}
