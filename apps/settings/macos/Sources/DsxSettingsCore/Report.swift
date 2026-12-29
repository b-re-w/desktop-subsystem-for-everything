import Foundation

/// One line of `settings --json`: what a subsystem's program says of its installed systems.
public struct Report: Decodable, Equatable, Sendable {
    /// Of the subsystem.
    public var version: String
    /// The subsystem runs, and did not answer its own program.
    public var unreachable: Bool
    public var instances: [Instance]

    public static func parse(_ line: String) -> Report? {
        try? JSONDecoder().decode(Report.self, from: Data(line.utf8))
    }
}

/// One installed system.
public struct Instance: Decodable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var sandbox: Bool
    /// Whether this one opens when none is named.
    public var `default`: Bool
    public var state: String
    public var problem: String
    public var options: [Setting]
    public var shares: [Share]
    public var folders: [String]
    public var ports: [GuestPort]
    /// Nil for a system that was installed whole.
    public var features: Features?
    /// Those it has, and those it can have.
    public var desktops: [Desktop]?
}

/// A desktop of a system, whose kernel it shares. One that keeps the system's programs is a part of it, and
/// any other has files and a state of its own.
public struct Desktop: Decodable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var recommended: Bool
    public var added: Bool
    public var keepsPrograms: Bool
    /// Empty for one that is a part of its system or is not added.
    public var state: String
    public var problem: String

    enum CodingKeys: String, CodingKey {
        case id, name, recommended, added, state, problem
        case keepsPrograms = "keeps_programs"
    }

    /// How it is, and whether the programs that are installed in the system are in it: that is known
    /// before it is added.
    public func text(_ texts: Texts) -> String {
        var lines: [String] = []
        if added {
            lines.append(texts[state.isEmpty ? "Desktop_Added" : "State_\(state)"])
        } else if recommended {
            lines.append(texts["Desktop_Recommended"])
        }
        if !problem.isEmpty { lines.append(problem) }
        lines.append(texts[keepsPrograms ? "Desktop_Same" : "Desktop_Apart"])
        return lines.joined(separator: "\n")
    }

    /// Whether its files are deleted with it, which the user is told before.
    public var deletesFiles: Bool { added && !keepsPrograms }
}

/// What a system comes with, piece by piece: its features, and how they go.
public struct Features: Decodable, Equatable, Sendable {
    /// How many bytes it takes to start, and how many are of no feature.
    public var always: Int64
    public var shared: Int64
    public var options: [Setting]
    public var all: [Feature]
    public var offline: Offline

    enum CodingKeys: String, CodingKey {
        case always, shared, options, offline
        case all = "features"
    }

    /// Those that are on this computer, or every one that `search` finds.
    public func found(_ search: String) -> [Feature] {
        let search = search.trimmingCharacters(in: .whitespaces)
        if search.isEmpty { return all.filter { $0.size > 0 } }
        return all.filter { $0.name.range(of: search, options: .caseInsensitive) != nil }
    }

    /// Whether any came by itself.
    public var hasUnchosen: Bool { !offline.on && all.contains { $0.size > 0 && !$0.chosen } }
}

/// Whether everything is to be on this computer, for use without the internet, and how many of its bytes are.
public struct Offline: Decodable, Equatable, Sendable {
    public var on: Bool
    public var here: Int64
    public var whole: Int64

    /// What turning it on brings, how far that is, or that it is done. `size` writes a number of bytes.
    public func text(_ texts: Texts, size: (Int64) -> String) -> String {
        if !on { return texts.fill("Offline_Off", size(whole - here)) }
        if here < whole { return texts.fill("Offline_Coming", size(here), size(whole)) }
        return texts.fill("Offline_All", size(whole))
    }
}

/// A feature of a system: a package it comes with. The sizes are in bytes.
public struct Feature: Decodable, Equatable, Sendable {
    public var name: String
    /// "none", "as used", "all" or "always".
    public var state: String
    /// The user chose it, so it does not go by itself.
    public var chosen: Bool
    public var size: Int64
    /// How much comes back when it is removed, and how much comes when it is added.
    public var frees: Int64
    public var comes: Int64
    /// As "2026-12-27".
    public var lastUsed: String?

    enum CodingKeys: String, CodingKey {
        case name, state, chosen, size, frees, comes
        case lastUsed = "last_used"
    }

    public var offersAdd: Bool { ["none", "as used"].contains(state) }
    public var offersRemove: Bool { ["as used", "all"].contains(state) }

    /// How it is, whose choice that was, and when it was used last, a day that `date` writes.
    public func text(_ texts: Texts, date: (String) -> String) -> String {
        var text = texts["Feature_\(state)"]
        if chosen && state != "always" {
            text = texts.fill("Item_Name", text, texts["Feature_Chosen"])
        }
        if let lastUsed {
            text = texts.fill("Item_Name", text, texts.fill("Feature_Last", date(lastUsed)))
        }
        return text
    }
}

/// A setting of a system: a switch, which is "on" or "off", or a text.
public struct Setting: Decodable, Equatable, Sendable {
    public var name: String
    public var `switch`: Bool
    public var value: String

    public func title(_ texts: Texts) -> String { texts["Option_\(name)"] }

    /// Whether this is the default user, and nobody is yet.
    public var needsUser: Bool { name == "default-user" && value.isEmpty }
}

/// The host's drives or one of its standard folders, and whether the system sees it.
public struct Share: Decodable, Equatable, Sendable {
    public var name: String
    public var on: Bool
}

/// A port of a system, and where the host's programs reach it. Foundation has a `Port` of its own.
public struct GuestPort: Decodable, Equatable, Sendable {
    public var port: UInt16
    /// Whether it is of UDP; of TCP otherwise, and where nothing is said of it.
    public var udp: Bool?
    public var program: String
    public var listening: Bool
    public var open: Bool
    public var hostPort: UInt16
    public var taken: Bool
    public var changeable: Bool

    enum CodingKeys: String, CodingKey {
        case port, udp, program, listening, open, taken, changeable
        case hostPort = "host_port"
    }

    /// What tells it from the others of its system, and the word a subsystem's program knows it by.
    public var word: String { udp == true ? "\(port)/udp" : String(port) }

    public func title(_ texts: Texts) -> String {
        texts.fill("Port_Name", "\(port) (\(udp == true ? "UDP" : "TCP"))")
    }

    /// Who listens.
    public func text(_ texts: Texts) -> String {
        listening ? texts.fill("Port_Listening", program) : texts["Port_Idle"]
    }

    /// That another program of the host has the port, or nil.
    public func warning(_ texts: Texts) -> String? {
        taken ? texts.fill("Port_Taken", String(hostPort)) : nil
    }
}

extension Instance {
    /// How it is, and that it is a sandbox when it is one.
    public func stateText(_ texts: Texts) -> String {
        let own = texts["State_\(state)"]
        return sandbox ? texts.fill("Item_Name", texts["Sandbox"], own) : own
    }

    /// The words that make this system the one that opens when none is named.
    public func makeDefault() -> [String] { ["set-default", id] }

    /// The words that open a terminal window, which asks for the default user.
    public func setUpUser() -> [String] { ["set-up-user", id] }

    /// The words that turn a setting on or off.
    public func turn(_ setting: Setting, _ on: Bool) -> [String] {
        ["option", id, setting.name, on ? "on" : "off"]
    }

    /// The words that have everything be on this computer, for use without the internet, or no more.
    public func useOffline(_ on: Bool) -> [String] { ["option", id, "offline", on ? "on" : "off"] }

    /// The words that give a setting the text that was typed, or nil when it has that already. An
    /// empty one is what it is without a choice, except for a command, which there is then none of.
    public func set(_ setting: Setting, to typed: String) -> [String]? {
        let typed = typed.trimmingCharacters(in: .whitespaces)
        if typed == setting.value { return nil }
        let none = typed.isEmpty && setting.name != "boot-command"
        return ["option", id, setting.name, none ? "--reset" : typed]
    }

    /// The words that add a feature, or remove it.
    public func feature(_ name: String, adds: Bool) -> [String] {
        ["features", id, adds ? "add" : "remove", name]
    }

    /// The words that add a desktop, or remove it.
    public func desktop(_ desktop: Desktop, adds: Bool) -> [String] {
        ["desktop", id, adds ? "add" : "remove", desktop.id]
    }

    /// The words that remove every feature that came by itself.
    public func removeUnchosen() -> [String] { ["features", id, "remove", "--unchosen"] }

    /// The words that share a folder of the host's, by its name or its path, or end that.
    public func share(_ what: String, _ on: Bool) -> [String] { ["share", id, what, on ? "on" : "off"] }

    /// The words that open or close a port. The host's port stays the one chosen.
    public func open(_ port: GuestPort, _ on: Bool) -> [String] {
        ["port", id, port.word, on ? "on" : "off"]
    }

    /// The port that was typed, or nil for what is none.
    public static func number(_ typed: String) -> UInt16? {
        let typed = typed.trimmingCharacters(in: .whitespaces)
        guard typed.allSatisfy({ $0.isASCII && $0.isNumber }), let number = UInt16(typed), number != 0
        else { return nil }
        return number
    }

    /// The words that give a port another number on the host. A closed port stays closed.
    public func move(_ port: GuestPort, to number: UInt16) -> [String] {
        open(port, port.open) + [String(number)]
    }
}
