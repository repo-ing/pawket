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

        expect(Links.firstLink(in: "https://x.com/a/status/1") == "https://x.com/a/status/1", "a bare link")
        expect(Links.firstLink(in: "Watch this HTTPS://Example.com/v now") == "HTTPS://Example.com/v",
               "a link in a sentence, any case")
        expect(Links.firstLink(in: "just words") == nil, "words")
        expect(Links.firstLink(in: "https://") == nil, "a scheme with nothing after it")
        expect(Links.firstLink(in: "ftp://example.com/a") == nil, "another scheme")
        expect(Links.firstLink(in: "ftp://h/?u=https://x.com/a") == nil, "a link inside another address")
        expect(Links.firstLink(in: "[clip](https://x.com/a)") == "https://x.com/a)",
               "a Markdown link; the page trims the closing bracket")
        expect(Links.firstLink(in: "<a href=\"https://x.com/a\">t</a>") == "https://x.com/a", "an HTML link")
        expect(Links.firstLink(in: "login me https://bank.example/x password hunter2") == "https://bank.example/x",
               "only the link, never the words around it")
        expect(Links.firstLink(in: "https://example.com/" + String(repeating: "a", count: 3000)) == nil,
               "an overlong link")

        let page = Links.pageAddress(base: base, text: "see https://x.com/a?q=a+b&c=1#t and more")
        expect(page?.absoluteString == "http://127.0.0.1:52011/?url=https%3A%2F%2Fx.com%2Fa%3Fq%3Da%2Bb%26c%3D1%23t",
               "only the link, with + & and # encoded: \(page?.absoluteString ?? "nil")")
        // The page reads it with URLSearchParams, which turns a raw + into a space.
        let read = page?.query?.dropFirst(4).replacingOccurrences(of: "+", with: " ").removingPercentEncoding
        expect(read == "https://x.com/a?q=a+b&c=1#t", "the page reads the link back unchanged")
        expect(Links.pageAddress(base: base, text: "no link") == nil, "no page without a link")
        expect(Links.pageAddress(base: URL(string: "http://evil.example:80")!, text: "https://x.com/a") == nil,
               "only the loopback page opens")

        expect(Links.fromSchemeLink(URL(string: "pawket://save?url=https%3A%2F%2Fx.com%2Fa")!) == "https://x.com/a",
               "pawket://save?url=")
        expect(Links.fromSchemeLink(URL(string: "pawket://save?text=look%20https%3A%2F%2Fx.com%2Fa")!) == "https://x.com/a",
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
