import AppKit
import LicencesCore
import SwiftUI

/// The row of a page that opens the licence screen. The screen reads its lists when it opens, and everything it read
/// is gone when it closes.
public struct LicencesRow: View {
    private let words: LicenceWords
    private let detail: String
    private let folders: () -> [LicenceFolder]
    private let more: (String) -> LicenceFolder?
    @State private var isOpen = false

    /// - Parameters:
    ///   - words: the words of the screen
    ///   - detail: the line under the row's title, where the app has one of its own
    ///   - folders: the folders that have the lists
    ///   - more: where another list is that a work says it has
    public init(words: LicenceWords, detail: String? = nil, folders: @escaping () -> [LicenceFolder],
                more: @escaping (String) -> LicenceFolder? = { _ in nil }) {
        self.words = words
        self.detail = detail ?? words["Card"]
        self.folders = folders
        self.more = more
    }

    public var body: some View {
        Button { isOpen = true } label: {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: words["Title"])
                    Text(verbatim: detail).font(.callout).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer()
                Image(systemName: "chevron.right").foregroundStyle(.tertiary).accessibilityHidden(true)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(words["Title"])
        .accessibilityHint(detail)
        .sheet(isPresented: $isOpen) { LicencesSheet(words: words, folders: folders(), more: more) }
    }
}

/// A list of works, or a work.
private enum Screen {
    case list(title: String, works: [Work], isFirst: Bool, search: String)
    case work(Work)
}

private struct LicencesSheet: View {
    let words: LicenceWords
    let folders: [LicenceFolder]
    let more: (String) -> LicenceFolder?
    @Environment(\.dismiss) private var dismiss
    @State private var works: [Work] = []
    @State private var shown: [Screen] = []
    /// The work that was opened last, which the list goes back to.
    @State private var opened: Int?

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Button { opened = lastWork; shown.removeLast() } label: { Image(systemName: "chevron.left") }
                    .keyboardShortcut("[", modifiers: .command)
                    .disabled(shown.count < 2)
                    .help(words["Back"])
                    .accessibilityLabel(words["Back"])
                Text(verbatim: title).font(.headline).lineLimit(1).accessibilityAddTraits(.isHeader)
                Spacer()
                Button(words["Close"]) { dismiss() }.keyboardShortcut(.cancelAction)
            }
            .padding(12)
            Divider()
            content.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(minWidth: 560, idealWidth: 760, minHeight: 420, idealHeight: 620)
        .onAppear {
            works = readLicences(folders, language: words.language)
            shown = [.list(title: words["Title"], works: works.filter(\.of.isEmpty), isFirst: true, search: "")]
        }
    }

    private var title: String {
        switch shown.last {
        case .list(let title, _, _, _): return title
        case .work(let work): return work.name
        case nil: return words["Title"]
        }
    }

    private var lastWork: Int? {
        if case .work(let work) = shown.last { return work.id }
        return nil
    }

    @ViewBuilder private var content: some View {
        switch shown.last {
        case .list(_, let listed, let isFirst, let search):
            if listed.isEmpty {
                VStack(spacing: 8) {
                    Text(verbatim: words["Missing_Title"]).font(.title3)
                    Text(verbatim: words.fill("Missing_Text", folders.first?.path.path ?? "")).foregroundStyle(.secondary)
                }
                .padding(40)
            } else {
                WorksPage(words: words, works: listed, isFirst: isFirst, opened: opened, search: Binding(
                    get: { search },
                    set: { shown[shown.count - 1] = .list(title: title, works: listed, isFirst: isFirst, search: $0) }
                )) { shown.append(.work($0)) }
                    .id(shown.count)
            }
        case .work(let work):
            WorkPage(words: words, work: work, parts: parts(of: work)) {
                opened = nil
                shown.append(.list(title: work.name, works: inside(work), isFirst: false, search: ""))
            }
            .id(work.id)
        case nil:
            Color.clear
        }
    }

    private func another(_ work: Work) -> LicenceFolder? {
        work.more.isEmpty ? nil : more(work.more).flatMap { $0.hasList ? $0 : nil }
    }

    /// What the row that opens them says, or nothing when it has none.
    private func parts(of work: Work) -> String? {
        if another(work) != nil { return words["Parts"] }
        let count = works.filter { $0.of == work.key }.count
        return count == 0 ? nil : "\(words["Parts"]) (\(count))"
    }

    private func inside(_ work: Work) -> [Work] {
        if let another = another(work) { return readLicences([another], language: words.language) }
        return works.filter { $0.of == work.key }
    }
}

/// The list: the word of thanks, the large works, then the others.
private struct WorksPage: View {
    let words: LicenceWords
    let works: [Work]
    let isFirst: Bool
    let opened: Int?
    @Binding var search: String
    let open: (Work) -> Void

    var body: some View {
        let shown = groups(works, words: words, search: search, isFirst: isFirst)
        let count = shown.reduce(0) { $0 + $1.rows.count }
        let found = count == 0 ? words["None"] : words.fill("Found", String(count))
        VStack(spacing: 0) {
            HStack {
                TextField(words["Search"], text: $search).textFieldStyle(.roundedBorder)
                if !search.isEmpty { Text(verbatim: found).font(.callout).foregroundStyle(.secondary) }
            }
            .padding(12)
            ScrollViewReader { scroller in
                // A list makes the rows in sight, however many works there are.
                List {
                    if isFirst && search.isEmpty {
                        Text(verbatim: words["Thanks"]).font(.title3).padding(.vertical, 8)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    ForEach(shown) { group in
                        Section {
                            ForEach(group.rows) { row in
                                Button { open(row.work) } label: { RowLabel(row: row) }
                                    .buttonStyle(.plain)
                                    .accessibilityElement(children: .ignore)
                                    .accessibilityLabel(row.spoken)
                                    .accessibilityAddTraits(.isButton)
                                    .id(row.id)
                            }
                        } header: {
                            if !group.title.isEmpty { Text(verbatim: group.title).accessibilityAddTraits(.isHeader) }
                        }
                    }
                }
                .listStyle(.inset)
                .onAppear { if let opened { scroller.scrollTo(opened, anchor: .center) } }
            }
        }
        // The focus stays in the field, so VoiceOver is told.
        .onChange(of: search) { if !$0.isEmpty { say(found) } }
    }
}

private struct RowLabel: View {
    let row: WorkRow

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline) {
                    Text(verbatim: row.work.name).font(row.isLarge ? .title2.weight(.semibold) : .body)
                    Text(verbatim: row.work.version).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                }
                if !row.detail.isEmpty {
                    Text(verbatim: row.detail).font(row.isLarge ? .body : .callout).lineLimit(2)
                        .foregroundStyle(row.isLarge ? .primary : .secondary)
                }
                if !row.holders.isEmpty {
                    Text(verbatim: row.holders).font(.callout).foregroundStyle(.secondary)
                }
                if row.isLarge { Text(verbatim: row.licence).font(.callout).foregroundStyle(.secondary) }
            }
            Spacer(minLength: 12)
            if !row.isLarge {
                Text(verbatim: row.licence).font(.callout).foregroundStyle(.secondary)
                    .multilineTextAlignment(.trailing).frame(maxWidth: 200, alignment: .trailing)
            }
            Image(systemName: "chevron.right").foregroundStyle(.tertiary)
        }
        .padding(.vertical, row.isLarge ? 10 : 4)
        .contentShape(Rectangle())
    }
}

/// A work: the people first, then what it is under, and the texts last.
private struct WorkPage: View {
    let words: LicenceWords
    let work: Work
    let parts: String?
    let openParts: () -> Void
    /// Some have more than a hundred.
    private let firstHolders = 12
    @State private var showsAll = false

    var body: some View {
        let about = [work.purpose, work.about, work.version].filter { !$0.isEmpty }
        Form {
            Section {
                if !about.isEmpty { Text(verbatim: about.joined(separator: "\n")).foregroundStyle(.secondary) }
                fact(words["Holders"], holders)
                if work.holders.count > firstHolders && !showsAll {
                    Button(words.fill("All", String(work.holders.count))) { showsAll = true }
                }
                if !work.licence.isEmpty { fact(words["Licence"], words.licence(work.licence)) }
                if !work.products.isEmpty {
                    Text(verbatim: words.fill("In", work.products.joined(separator: ", ")))
                }
                if !work.changes.isEmpty { link(words["Changed"], work.changes, words["Changes"]) }
                if let parts { Button(parts, action: openParts) }
                if !work.offer.isEmpty { fact(words["Offer"], work.offer) }
            }
            Section {
                link(words["Page"], work.page)
                link(words["Source"], work.source)
                link(words["People"], work.people)
            }
            Section(words["Texts"]) {
                ForEach(Array(work.texts.enumerated()), id: \.offset) { TextCard(words: words, text: $0.element) }
            }
        }
        .formStyle(.grouped)
    }

    private var holders: String {
        if work.holders.isEmpty { return words["Nobody"] }
        return (showsAll ? work.holders : Array(work.holders.prefix(firstHolders))).joined(separator: "\n")
    }

    private func fact(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: title).font(.callout).foregroundStyle(.secondary)
            Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }

    /// A row that opens a page in the browser. The list has no other addresses than https ones.
    @ViewBuilder private func link(_ title: String, _ address: String, _ shown: String? = nil) -> some View {
        if address.hasPrefix("https://"), let page = URL(string: address) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: title)
                Link(shown ?? address, destination: page).font(.callout)
            }
        }
    }
}

/// A text in full, with its button to copy it. It is read when it comes into sight.
private struct TextCard: View {
    let words: LicenceWords
    let text: WorkText
    @State private var content = ""
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(verbatim: text.title)
                Spacer()
                Button(copied ? words["Copied"] : words["Copy"]) {
                    NSPasteboard.general.clearContents()
                    copied = NSPasteboard.general.setString(content, forType: .string)
                    if copied { say(words["Copied"]) }
                }
                .accessibilityLabel("\(copied ? words["Copied"] : words["Copy"]), \(text.title)")
            }
            FullText(text: content, name: text.title).frame(height: 360)
        }
        .onAppear {
            do { content = try text.read() } catch { content = error.localizedDescription }
        }
    }
}

/// A text of any length to read, select and search, which SwiftUI's own would lay out whole.
private struct FullText: NSViewRepresentable {
    let text: String
    let name: String

    func makeNSView(context: Context) -> NSScrollView {
        let scroller = NSTextView.scrollableTextView()
        if let view = scroller.documentView as? NSTextView {
            view.isEditable = false
            view.isSelectable = true
            view.isRichText = false
            view.usesFindBar = true
            view.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
            view.textColor = .labelColor
            view.textContainerInset = NSSize(width: 8, height: 8)
            view.setAccessibilityLabel(name)
        }
        return scroller
    }

    func updateNSView(_ scroller: NSScrollView, context: Context) {
        guard let view = scroller.documentView as? NSTextView, view.string != text else { return }
        view.string = text
    }
}

/// Has VoiceOver say something that took no focus.
@MainActor
private func say(_ words: String) {
    let element: NSResponder = NSApp.mainWindow ?? NSApp
    NSAccessibility.post(
        element: element, notification: .announcementRequested,
        userInfo: [.announcement: words, .priority: NSAccessibilityPriorityLevel.high.rawValue])
}
