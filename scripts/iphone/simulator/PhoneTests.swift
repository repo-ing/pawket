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
        XCTAssertGreaterThan(paste.frame.height, 70, "the button grew with the text")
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
        let add = shortcuts.buttons["Add Shortcut"]
        try fetchFile()
        try tapFile()
        whatsNew()
        try need(add, "Shortcuts asking to add it", 40, in: shortcuts)
        sleep(1)
        shot("add")
        add.tap()
        sleep(4)
        shot("added")
        shortcuts.terminate()

        try open()
        let fold = any(safari, "Add Pawket to your Share button")
        try reveal(fold, in: safari)
        still(fold)
        fold.tap()
        let get = safari.webViews.links["Get the shortcut"]
        if !get.waitForExistence(timeout: 5) {
            note("the fold needed a second tap")
            fold.tap()
        }
        try reveal(get, in: safari)
        shot("get")
        get.tap()
        sleep(8)
        clear()

        safari.activate()
        let connect = safari.webViews.links["Connect"]
        try need(connect, "Connect", 20)
        try reveal(connect, in: safari)
        shot("connect")
        connect.tap()
        letOpen()
        answer("connect", until: "Pawket is connected")
        shot("connected")
        safari.activate()
        sleep(2)
        shot("back")

        // Any page with a link will do; this one is the video itself.
        XCUIDevice.shared.system.open(URL(string: setting("CLIP"))!)
        sleep(6)
        try share()
        let pawket = any(safari, "Pawket")
        try reveal(pawket, in: safari)
        shot("share-pawket")
        pawket.tap()
        answer("share", until: "Saved to Photos")
        shot("share-end")
        try lookInPhotos()
    }

    /// An iCloud link on a phone that has never opened Shortcuts.
    func testFirstLink() throws {
        XCUIDevice.shared.system.open(URL(string: "https://www.icloud.com/shortcuts/85f6b11f2827451da6d1f5b82b11816a")!)
        sleep(12)
        shot("first")
        note("first: \(words())")
        whatsNew()
        sleep(3)
        shot("then")
        note("then: \(words())")
        try need(shortcuts.buttons["Add Shortcut"], "Add Shortcut", 20, in: shortcuts)
    }

    /// The same file, on a phone where Shortcuts has been open before.
    func testFileLater() throws {
        shortcuts.launch()
        sleep(6)
        clear()
        shot("used-before")
        shortcuts.terminate()
        try tryFile("closed")
        shortcuts.activate()
        sleep(3)
        try tryFile("still open")
        let copy = "https://raw.githubusercontent.com/repo-ing/pawket/iphone-test/assets/iphone/Pawket.shortcut"
        XCUIDevice.shared.system.open(URL(string: "shortcuts://import-shortcut?name=Pawket&url=\(encoded(copy))")!)
        sleep(8)
        clear()
        try tryFile("after a refusal")
    }

    /// What Safari does with a link from iCloud, and with the file by other names.
    func testOtherLinks() throws {
        let cloud = "https://www.icloud.com/shortcuts/85f6b11f2827451da6d1f5b82b11816a"
        for (name, link) in [("icloud", cloud), ("icloud import", "shortcuts://import-shortcut?url=\(encoded(cloud))")] {
            XCUIDevice.shared.system.open(URL(string: link)!)
            sleep(15)
            shot(name.replacingOccurrences(of: " ", with: "-"))
            note("\(name): \(words())")
            shortcuts.terminate()
            safari.terminate()
        }
        for type in ["application/x-apple-shortcut", "application/vnd.apple.shortcut", "application/x-plist"] {
            XCUIDevice.shared.system.open(URL(string: "\(setting("PROBE"))?type=\(type)")!)
            sleep(10)
            shot("type-" + type.replacingOccurrences(of: "/", with: "-"))
            note("as \(type): \(words())")
            safari.terminate()
        }
    }

    private func tryFile(_ when: String) throws {
        try tapFile()
        let add = shortcuts.buttons.matching(NSPredicate(format: "label CONTAINS 'Add Shortcut' OR label CONTAINS 'Replace'")).firstMatch
        let works = add.waitForExistence(timeout: 25)
        shot("file-" + when.replacingOccurrences(of: " ", with: "-"))
        note("Shortcuts \(when): \(works ? "asks to add it" : "nothing: " + words())")
        shortcuts.terminate()
    }

    private func encoded(_ link: String) -> String {
        link.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
    }

    private func clear() {
        for _ in 0 ..< 4 {
            guard let button = read().first(where: { ["OK", "Continue"].contains($0.word) }) else { return }
            shot("clear")
            tap(button.place)
            sleep(2)
        }
    }

    private func fetchFile() throws {
        let page = URL(string: setting("LINK"))!
        XCUIDevice.shared.system.open(URL(string: "http://\(page.host!):\(page.port!)/Pawket.shortcut")!)
        try welcome()
        try need(safari.buttons["Download"], "the question", 60)
        shot("file-ask")
        safari.buttons["Download"].tap()
        sleep(4)
    }

    private func tapFile() throws {
        files.launch()
        sleep(4)
        for place in ["Browse", "On My iPhone", "Downloads"] {
            let row = files.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@ AND elementType != %d", place, XCUIElement.ElementType.image.rawValue)).firstMatch
            guard row.waitForExistence(timeout: 4) else { continue }
            row.tap()
            sleep(2)
        }
        let file = files.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH 'Pawket'")).firstMatch
        try need(file, "the shortcut in Files", 10, in: files)
        file.tap()
    }

    /// With the shortcut there, the page puts a video straight in Photos.
    func testToPhotos() throws {
        try open()
        shot("paste")
        try pasteLink()
        let button = safari.webViews.buttons["Save video"]
        try need(button, "Save video", 30)
        button.tap()
        let take = safari.webViews.links["Save to Photos"]
        try need(take, "Save to Photos", 60)
        shot("ready")
        take.tap()
        letOpen()
        answer("photos", until: "Saved to Photos")
        shot("end")
        safari.activate()
        try need(any(safari, "Look in your Photos"), "where to look", 20)
        shot("look")
        try lookInPhotos()
    }

    private func lookInPhotos() throws {
        photos.launch()
        for _ in 0 ..< 3 {
            guard photos.buttons["Continue"].waitForExistence(timeout: 4) else { break }
            photos.buttons["Continue"].tap()
        }
        sleep(4)
        shot("in-photos")
    }

    /// Safari asks before it opens another app.
    private func letOpen() {
        for _ in 0 ..< 5 {
            sleep(1)
            guard let open = read().last(where: { $0.word == "Open" }) else { continue }
            shot("asks")
            tap(open.place)
            return
        }
        note("Safari didn't ask: \(words())")
    }

    private func words() -> String {
        read().map(\.word).joined(separator: " | ")
    }

    /// Say yes to whatever the shortcut asks, until it says it is done.
    private func answer(_ name: String, until done: String = "Saved to Photos") {
        var pressed: [String] = []
        for turn in 0 ..< 45 {
            sleep(1)
            let words = read()
            if words.contains(where: { $0.word.contains(done) }) { pressed.append("done"); break }
            let answers = ["Video", "Always Allow", "Allow", "Allow Once", "Allow Full Access", "Allow Access to All Photos", "OK"]
            guard let answer = answers.lazy.compactMap({ answer in words.first { $0.word == answer } }).first else {
                if turn % 15 == 14 { shot("\(name)-wait") }
                continue
            }
            pressed.append(answer.word)
            shot("\(name)-\(answer.word.lowercased().replacingOccurrences(of: " ", with: "-"))")
            tap(answer.place)
        }
        note("\(name), answered: \(pressed.joined(separator: ", "))")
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
        still(button)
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
            // A video on the page takes the first tap for its own buttons.
            for _ in 0 ..< 3 where !direct.exists {
                more.tap()
                sleep(2)
            }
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

    /// What a new iPhone's Shortcuts shows first.
    private func whatsNew() {
        let go = shortcuts.buttons["Continue"]
        guard go.waitForExistence(timeout: 15) else { return }
        shot("whats-new")
        note("Shortcuts says what is new first")
        go.tap()
    }

    /// Waits until the page has stopped moving, as a person would.
    private func still(_ element: XCUIElement) {
        var last = CGRect.null
        for _ in 0 ..< 12 {
            let now = element.exists ? element.frame : .null
            if !now.isNull && now == last { return }
            last = now
            usleep(700_000)
        }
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
