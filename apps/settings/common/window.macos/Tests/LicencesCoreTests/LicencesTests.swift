import Foundation
import XCTest

@testable import LicencesCore

/// The list of works that the licence screen shows, from files as a package has them.
final class LicencesTests: XCTestCase {
    private var root = URL(fileURLWithPath: "/")
    private let texts = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appendingPathComponent("../../../licences/texts").standardizedFileURL
    // "Ann's licence" and two line ends, as Python's gzip packs them.
    private let packed = Data(base64Encoded: "H4sIAAAAAAAC/3PMy1MvVsjJTE7NS07l4gIATzKXnw8AAAA=")!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws { try FileManager.default.removeItem(at: root) }

    private func list(_ name: String, _ works: String...) throws -> LicenceFolder {
        let folder = root.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let text = "\"texts\":[{\"title\":\"LICENSE\",\"at\":0,\"size\":\(packed.count)}]"
        let listed = works.map { "{\($0),\(text)}" }.joined(separator: ",")
        try Data("{\"format\":1,\"works\":[\(listed)]}".utf8).write(to: folder.appendingPathComponent("licences.json"))
        try packed.write(to: folder.appendingPathComponent("licence-texts.gz"))
        return LicenceFolder(folder)
    }

    private func product() throws -> LicenceFolder {
        try list(
            "one",
            #""id":"linux","name":"Linux","group":"foundation","licence_name":"GPL WITH Note","holders":["Linus Torvalds"],"purpose":{"en":"The kernel","ko":"커널"}"#,
            #""id":"b","name":"beta","group":"library","licence_name":"MIT OR Apache","about":"Reads things""#,
            #""id":"a","name":"Alpha","group":"library","licence_name":"MIT","holders":["(c) A","(c) B","(c) Jürgen"]"#)
    }

    func test_x_nfr6_the_large_works_stand_above_the_others() throws {
        let words = LicenceWords(folder: texts, language: "ko")
        let shown = groups(readLicences([try product()], language: "ko"), words: words)
        XCTAssertEqual(shown.map { $0.rows.map(\.work.name) }, [["Linux"], ["Alpha", "beta"]])
        XCTAssertEqual(shown[0].title, "이 제품의 바탕 (1)")
        XCTAssertEqual(shown[0].rows[0].detail, "커널")
        XCTAssertEqual(shown[0].rows[0].spoken, "Linux, 커널, Linus Torvalds, GPL + Note")
        XCTAssertEqual(shown[1].rows[0].holders, "(c) A (+2)")
    }

    func test_x_nfr6_a_search_looks_at_names_holders_and_licences() throws {
        let words = LicenceWords(folder: texts, language: "en")
        let works = readLicences([try product()], language: "en")
        func found(_ search: String) -> [WorkRow] { groups(works, words: words, search: search).flatMap(\.rows) }
        XCTAssertEqual(found("torvalds").map(\.work.name), ["Linux"])
        XCTAssertEqual(found("apache mit").map(\.work.name), ["beta"])
        // The row shows the one that was searched for.
        XCTAssertEqual(found("jurgen").map(\.holders), ["(c) Jürgen (+2)"])
        XCTAssertEqual(found("nobody at all"), [])
    }

    func test_x_nfr6_what_several_products_have_is_listed_once_with_their_names() throws {
        let alpha = #""id":"a","name":"alpha""#
        var one = try list("DSL", alpha, #""id":"glibc","name":"glibc","offer":"one""#)
        var two = try list("DSG", alpha, #""id":"glibc","name":"glibc","offer":"two""#)
        one.product = "DSL"
        two.product = "DSG"
        let works = readLicences([one, two], language: "en")
        XCTAssertEqual(works.map(\.offer), ["", "one", "two"])
        XCTAssertEqual(works[0].products, ["DSL", "DSG"])
    }

    #if canImport(Darwin)
    func test_x_nfr6_a_text_is_read_as_it_is() throws {
        let works = readLicences([try product()], language: "en")
        XCTAssertEqual(try works[0].texts[0].read(), "Ann's licence")
    }
    #endif
}
