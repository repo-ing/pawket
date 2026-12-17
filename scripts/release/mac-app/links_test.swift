// Checks for Links.swift. Compile with it and run:
//   swiftc -parse-as-library Links.swift links_test.swift -o links-test && ./links-test
import Foundation

nonisolated(unsafe) var failures = 0

func expect(_ condition: Bool, _ what: String) {
    if !condition {
        failures += 1
        print("FAIL: \(what)")
    }
}

@main
struct LinksTest {
    static func main() {
        let base = URL(string: "http://127.0.0.1:52011")!

        expect(Links.hasLink("https://x.com/a/status/1"), "a bare link")
        expect(Links.hasLink("Watch this HTTPS://Example.com/v now"), "a link in a sentence, any case")
        expect(!Links.hasLink("just words"), "words")
        expect(!Links.hasLink("https://"), "a scheme with nothing after it")
        expect(!Links.hasLink("ftp://example.com/a"), "another scheme")

        let page = Links.pageAddress(base: base, text: "see https://x.com/a/status/1?s=20&t=x")
        expect(page?.absoluteString == "http://127.0.0.1:52011/?text=see%20https://x.com/a/status/1?s%3D20%26t%3Dx",
               "the text is one query value: \(page?.absoluteString ?? "nil")")
        let parsed = URLComponents(url: page!, resolvingAgainstBaseURL: false)?.queryItems?.first?.value
        expect(parsed == "see https://x.com/a/status/1?s=20&t=x", "the page reads the text back unchanged")
        expect(Links.pageAddress(base: base, text: "no link") == nil, "no page without a link")
        expect(Links.pageAddress(base: URL(string: "http://evil.example:80")!, text: "https://x.com/a") == nil,
               "only the loopback page opens")
        let long = "https://example.com/" + String(repeating: "a", count: 10_000)
        let longText = URLComponents(url: Links.pageAddress(base: base, text: long)!, resolvingAgainstBaseURL: false)?
            .queryItems?.first?.value
        expect(longText?.count == Links.maxText, "long text is cut")

        expect(Links.fromSchemeLink(URL(string: "pawket://save?url=https%3A%2F%2Fx.com%2Fa")!) == "https://x.com/a",
               "pawket://save?url=")
        expect(Links.fromSchemeLink(URL(string: "pawket://save?text=look%20https%3A%2F%2Fx.com%2Fa")!) == "look https://x.com/a",
               "pawket://save?text=")
        expect(Links.fromSchemeLink(URL(string: "pawket://save?url=javascript%3Aalert(1)")!) == nil, "no web link")
        expect(Links.fromSchemeLink(URL(string: "pawket://delete?url=https%3A%2F%2Fx.com")!) == nil, "only save")
        expect(Links.fromSchemeLink(URL(string: "https://save?url=https%3A%2F%2Fx.com")!) == nil, "only pawket://")

        if failures > 0 {
            print("\(failures) link checks failed")
            exit(1)
        }
        print("All link checks passed")
    }
}
