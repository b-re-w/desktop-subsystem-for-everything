import Combine
import Foundation

/// An installed system in the list, told apart by its kind and its id.
public struct Item: Identifiable, Equatable, Sendable {
    public struct ID: Hashable, Sendable {
        public let kind: Kind
        public let id: String
    }

    public let kind: Kind
    public let instance: Instance
    public var id: ID { ID(kind: kind, id: instance.id) }
}

/// What the window shows. It holds only what the subsystems' programs said last, and has them make
/// each change.
@MainActor
public final class SettingsModel: ObservableObject {
    public let texts: Texts
    /// Every system, each kind's together.
    @Published public private(set) var items: [Item] = []
    /// The version of each subsystem that said it, and its update.
    @Published public private(set) var updates: [Update] = []
    /// Every subsystem said what it has.
    @Published public private(set) var known = false
    /// What keeps the list from being whole, or nil.
    @Published public private(set) var notice: String?
    /// Why the last change was not made, or nil.
    @Published public private(set) var refused: String?
    /// How many changes were refused: a row shows again what it has when this moves.
    @Published public private(set) var refusals = 0

    private struct Source {
        let kind: Kind
        let subsystem: Subsystem
        var following: Task<Void, Never>?
        var report: Report?
        var missing: String?
        var update: Update
    }

    private var sources: [Source]

    public init(texts: Texts, subsystems: [(Kind, Subsystem)]) {
        self.texts = texts
        sources = subsystems.map { Source(kind: $0.0, subsystem: $0.1, update: Update(kind: $0.0)) }
    }

    /// Follows each subsystem whose program does not run.
    public func follow() {
        for index in sources.indices where sources[index].following == nil {
            let subsystem = sources[index].subsystem
            sources[index].following = Task { [weak self] in
                var missing: String?
                do {
                    for try await line in subsystem.follow() {
                        self?.told(index, line)
                    }
                } catch {
                    missing = (error as? Failure)?.why ?? error.localizedDescription
                }
                // One that `rest` let go of is not this subsystem's any more.
                if !Task.isCancelled { self?.ended(index, missing) }
            }
        }
    }

    /// Lets go of the programs, for a window nobody sees.
    public func rest() {
        for index in sources.indices {
            sources[index].following?.cancel()
            sources[index].following = nil
        }
    }

    private func told(_ index: Int, _ line: String) {
        // A line that is no report changes nothing of what is shown.
        guard !Task.isCancelled, let report = Report.parse(line) else { return }
        sources[index].report = report
        sources[index].update.told(report)
        sources[index].missing = nil
        show()
    }

    private func ended(_ index: Int, _ missing: String?) {
        sources[index].following = nil
        sources[index].missing = missing
        show()
    }

    private func show() {
        items = sources.flatMap { source in
            (source.report?.instances ?? []).map { Item(kind: source.kind, instance: $0) }
        }
        updates = sources.filter { $0.report != nil }.map(\.update)
        known = sources.allSatisfy { $0.report != nil }
        if let missing = sources.lazy.compactMap(\.missing).first {
            notice = texts.fill("Notice", texts["Missing_Title"], missing)
        } else if sources.contains(where: { $0.report?.unreachable == true }) {
            notice = texts["Unreachable_Text"]
        } else {
            notice = nil
        }
    }

    public func item(_ id: Item.ID?) -> Item? { items.first { $0.id == id } }

    public func makeDefault(_ item: Item) async {
        await change(item, item.instance.makeDefault())
    }

    public func setUpUser(of item: Item) async {
        await change(item, item.instance.setUpUser())
    }

    public func turn(_ setting: Setting, of item: Item, _ on: Bool) async {
        await change(item, item.instance.turn(setting, on))
    }

    public func set(_ setting: Setting, of item: Item, to typed: String) async {
        if let words = item.instance.set(setting, to: typed) {
            await change(item, words)
        }
    }

    public func open(_ port: GuestPort, of item: Item, _ on: Bool) async {
        await change(item, item.instance.open(port, on))
    }

    public func move(_ port: GuestPort, of item: Item, to typed: String) async {
        guard let number = Instance.number(typed) else {
            refuse(texts["Port_Invalid"])
            return
        }
        if number != port.hostPort {
            await change(item, item.instance.move(port, to: number))
        }
    }

    public func share(_ what: String, with item: Item, _ on: Bool) async {
        await change(item, item.instance.share(what, on))
    }

    public func feature(_ name: String, of item: Item, adds: Bool) async {
        await change(item, item.instance.feature(name, adds: adds))
    }

    public func desktop(_ desktop: Desktop, of item: Item, adds: Bool) async {
        await change(item, item.instance.desktop(desktop, adds: adds))
    }

    public func useOffline(_ on: Bool, of item: Item) async {
        await change(item, item.instance.useOffline(on))
    }

    public func removeUnchosen(of item: Item) async {
        await change(item, item.instance.removeUnchosen())
    }

    /// Does what the button of a subsystem's version says.
    public func update(_ kind: Kind) async {
        guard let index = sources.firstIndex(where: { $0.kind == kind }),
            let words = sources[index].update.press()
        else { return }
        show()
        do {
            let printed = try await sources[index].subsystem.run(words)
            sources[index].update.done(.success(printed))
        } catch {
            let failure = error as? Failure ?? Failure(error.localizedDescription)
            sources[index].update.done(.failure(failure))
        }
        show()
    }

    /// Has the system's program make a change, which it tells as any other.
    private func change(_ item: Item, _ words: [String]) async {
        guard let source = sources.first(where: { $0.kind == item.kind }) else { return }
        do {
            try await source.subsystem.run(words)
            refused = nil
        } catch {
            refuse((error as? Failure)?.why ?? error.localizedDescription)
        }
    }

    private func refuse(_ why: String) {
        refused = texts.fill("Notice", texts["Error_Title"], why)
        refusals += 1
    }
}
