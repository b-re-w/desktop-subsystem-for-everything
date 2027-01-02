import Foundation

/// The words of the screen in one language, from the tables that the apps of every host read
/// (`apps/settings/common/licences/texts`). An app's bundle carries them.
public struct LicenceWords: Sendable {
    public let language: String
    private let table: [String: String]

    public init(folder: URL, language: String) {
        func read(_ name: String) -> [String: String]? {
            guard let data = try? Data(contentsOf: folder.appendingPathComponent("\(name).json")) else { return nil }
            return try? JSONDecoder().decode([String: String].self, from: data)
        }
        self.language = language
        table = read(language) ?? read("en") ?? [:]
    }

    public subscript(_ key: String) -> String { table[key] ?? key }

    public func fill(_ key: String, _ value: String) -> String {
        self[key].replacingOccurrences(of: "{0}", with: value)
    }

    /// A licence by its own name, with the words between the names of several in this language.
    public func licence(_ name: String) -> String {
        [(" OR ", "Or"), (" AND ", "And"), (" WITH ", "With")].reduce(name) { name, between in
            name.replacingOccurrences(of: between.0, with: " \(self[between.1]) ")
        }
    }
}

/// A folder that has a list of works (`licences.json`, which `licences/listing.py` describes), and the name of
/// the product it is of, for an app that shows several.
public struct LicenceFolder: Equatable, Sendable {
    public var path: URL
    public var product: String

    public init(_ path: URL, product: String = "") {
        self.path = path
        self.product = product
    }

    var list: URL { path.appendingPathComponent("licences.json") }
    public var hasList: Bool { FileManager.default.fileExists(atPath: list.path) }
}

/// A text of a work's licence or notices. It stays on the disk until somebody reads it.
public struct WorkText: Equatable, Sendable {
    public let title: String
    let file: URL
    let at: UInt64
    let size: Int

    /// The whole text, as the work has it.
    public func read() throws -> String {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        try handle.seek(toOffset: at)
        let packed = try handle.read(upToCount: size) ?? Data()
        // A gzip member with no name in it: ten bytes, the text, and eight bytes to check it by.
        guard packed.count == size, size > 18, packed.starts(with: [0x1f, 0x8b, 8, 0]) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        let text = String(decoding: try inflate(Data(packed.dropFirst(10).dropLast(8))), as: UTF8.self)
        return String(text.reversed().drop { $0 == "\n" }.reversed())
    }
}

private func inflate(_ data: Data) throws -> Data {
    #if canImport(Darwin)
    return try (data as NSData).decompressed(using: .zlib) as Data
    #else
    throw CocoaError(.featureUnsupported)
    #endif
}

/// Something that others made and the product has in it.
public struct Work: Identifiable, Equatable, Sendable {
    /// Its place in the lists that were read, as one work can be in them twice with different sources.
    public let id: Int
    public let key: String
    public let name: String
    public let version: String
    /// "foundation", "part" or "library".
    public let group: String
    /// The key of the work that it is a part of.
    public let of: String
    /// Its licence by name, with OR, AND and WITH as SPDX writes them.
    public let licence: String
    /// Whose it is, as its own licence or notice says.
    public let holders: [String]
    /// What it does in the product, in the language of the screen.
    public let purpose: String
    /// What it is in its makers' own words.
    public let about: String
    public let page: String
    public let source: String
    public let people: String
    /// Where the project's changes to it are; empty when it is as its makers made it.
    public let changes: String
    /// Where its whole source is, for a licence that asks for it.
    public let offer: String
    /// Another list that has what is inside it.
    public let more: String
    public let texts: [WorkText]
    /// The products whose lists have it.
    public internal(set) var products: [String]
}

private struct Listed: Decodable {
    struct Text: Decodable {
        let title: String
        let at: UInt64
        let size: Int
    }
    struct One: Decodable {
        let id: String
        let name: String
        let version, group, of, licence_name, about, page, source, people, changes, offer, more: String?
        let holders: [String]?
        let purpose: [String: String]?
        let texts: [Text]
    }
    let works: [One]
}

/// The works of every folder that has a list, each once, with the products it is in. A work whose source is
/// offered elsewhere for each product stays apart for each.
public func readLicences(_ folders: [LicenceFolder], language: String) -> [Work] {
    var works: [Work] = []
    var known: [[String]: Int] = [:]
    for folder in folders where folder.hasList {
        guard let data = try? Data(contentsOf: folder.list),
              let list = try? JSONDecoder().decode(Listed.self, from: data) else { continue }
        let texts = folder.path.appendingPathComponent("licence-texts.gz")
        for one in list.works {
            let key = [one.id, one.version ?? "", one.of ?? "", one.offer ?? "", one.changes ?? ""]
            let product = folder.product.isEmpty ? [] : [folder.product]
            if let same = known[key] {
                works[same].products += product
                continue
            }
            known[key] = works.count
            works.append(Work(
                id: works.count, key: one.id, name: one.name, version: one.version ?? "",
                group: one.group ?? "library", of: one.of ?? "", licence: one.licence_name ?? "",
                holders: one.holders ?? [], purpose: one.purpose?[language] ?? one.purpose?["en"] ?? "",
                about: one.about ?? "", page: one.page ?? "", source: one.source ?? "", people: one.people ?? "",
                changes: one.changes ?? "", offer: one.offer ?? "", more: one.more ?? "",
                texts: one.texts.map { WorkText(title: $0.title, file: texts, at: $0.at, size: $0.size) },
                products: product))
        }
    }
    return works
}

/// A group of the screen's list. That of what one work is made of has no title.
public struct WorkGroup: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let rows: [WorkRow]
}

/// A work in the list. The large ones stand out.
public struct WorkRow: Identifiable, Equatable, Sendable {
    public let work: Work
    public let isLarge: Bool
    public let detail: String
    public let holders: String
    public let licence: String
    public var id: Int { work.id }
    /// What VoiceOver says of it.
    public var spoken: String {
        [work.name, work.version, detail, holders, licence].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

/// What the list shows of `works` while `search` is searched for: each of its words in the name, the holders, the
/// licence or the description of a work.
public func groups(_ works: [Work], words: LicenceWords, search: String = "", isFirst: Bool = true) -> [WorkGroup] {
    let searched = search.split(separator: " ").map(String.init)
    func has(_ text: String, _ word: String) -> Bool {
        text.range(of: word, options: [.caseInsensitive, .diacriticInsensitive]) != nil
    }
    func row(_ work: Work) -> WorkRow {
        let isLarge = work.group == "foundation"
        var detail = work.purpose.isEmpty ? work.about : work.purpose
        if !work.products.isEmpty {
            let within = words.fill("In", work.products.joined(separator: ", "))
            detail = detail.isEmpty ? within : "\(detail) (\(within))"
        }
        // All of them are on the work's own page. The row has the first ones, or those that are searched for, and
        // says how many more there are.
        let few = isLarge ? 2 : 1
        func isSearched(_ holder: String) -> Bool { searched.contains { has(holder, $0) } }
        let ordered = work.holders.filter(isSearched) + work.holders.filter { !isSearched($0) }
        var holders = ordered.prefix(few).joined(separator: "\n")
        if work.holders.count > few { holders += " (+\(work.holders.count - few))" }
        return WorkRow(work: work, isLarge: isLarge, detail: detail, holders: holders, licence: words.licence(work.licence))
    }
    let found = works.filter { work in
        searched.allSatisfy { word in
            ([work.name, work.licence, work.purpose, work.about] + work.holders).contains { has($0, word) }
        }
    }
    return ["foundation", "part", "library"].compactMap { group in
        var works = found.filter { $0.group == group }
        if works.isEmpty { return nil }
        // The large works stand in the order the product names them in, the others by their names.
        if group != "foundation" { works.sort { $0.name.lowercased() < $1.name.lowercased() } }
        let title = isFirst ? "\(words["Group_\(group)"]) (\(works.count))" : ""
        return WorkGroup(id: group, title: title, rows: works.map(row))
    }
}
