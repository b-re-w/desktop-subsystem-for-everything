import AppKit
import DsxSettingsCore
import SwiftUI

/// The page of one system: its desktops, its settings, its ports at the host's localhost, its shared folders, and
/// its features.
struct InstancePage: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item

    private var instance: Instance { item.instance }

    var body: some View {
        let texts = model.texts
        Form {
            Section {
                LabeledContent(texts["Kind_\(item.kind.tag)"], value: instance.stateText(texts))
                if !instance.problem.isEmpty {
                    Words(texts.fill("Notice", texts["Problem_Title"], instance.problem))
                }
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(texts["Default_Title"])
                        Words(texts["Default_Text"]).font(.callout).foregroundStyle(.secondary)
                    }
                    Spacer()
                    // Another one is made the default there, so this one is never turned off.
                    Switch(texts["Default_Title"], on: instance.default) { _ in
                        await model.makeDefault(item)
                    }
                    .labelsHidden()
                    .disabled(instance.default)
                }
            }
            if let desktops = instance.desktops, !desktops.isEmpty {
                Section {
                    ForEach(desktops, id: \.id) { DesktopRow(item: item, desktop: $0) }
                } header: {
                    Heading(title: texts["Desktops_Title"], text: texts["Desktops_Text"])
                }
            }
            Section {
                OptionRows(item: item, options: instance.options)
            } header: {
                Heading(title: texts["Options_Title"], text: texts["Options_Text"])
            }
            Section {
                if instance.ports.isEmpty {
                    Words(texts["Ports_Empty"]).foregroundStyle(.secondary)
                }
                ForEach(instance.ports, id: \.word) { port in
                    PortRow(item: item, port: port)
                }
            } header: {
                Heading(title: texts["Ports_Title"], text: texts["Ports_Text"])
            }
            Section {
                ForEach(instance.shares, id: \.name) { share in
                    ShareRow(item: item, share: share)
                }
                ForEach(instance.folders, id: \.self) { folder in
                    FolderRow(item: item, folder: folder)
                }
                Button(texts["Folder_Add"] + "…") { addFolder() }
            } header: {
                Heading(title: texts["Folders_Title"], text: texts["Folders_Text"])
            }
            if let features = instance.features {
                FeatureSections(item: item, features: features)
            }
        }
        .formStyle(.grouped)
        .navigationTitle(instance.name)
    }

    private func addFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.message = model.texts["Folder_Add"]
        panel.begin { answer in
            guard answer == .OK, let folder = panel.url else { return }
            Task { @MainActor in await model.share(folder.path, with: item, true) }
        }
    }
}

private struct OptionRows: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let options: [Setting]

    var body: some View {
        ForEach(options, id: \.name) { setting in
            if setting.switch {
                Switch(setting.title(model.texts), on: setting.value == "on") {
                    await model.turn(setting, of: item, $0)
                }
            } else {
                TextRow(item: item, setting: setting)
            }
        }
    }
}

/// A desktop that a system has or can have.
private struct DesktopRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let desktop: Desktop
    @State private var busy = false
    /// The user pressed the button once, and is told that its files are deleted.
    @State private var asked = false

    var body: some View {
        let texts = model.texts
        let asks = asked && desktop.deletesFiles
        let label = texts[desktop.added ? (asks ? "Desktop_Delete" : "Feature_Remove") : "Feature_Add"]
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: desktop.name)
                Words(asks ? texts["Desktop_Deletes"] : desktop.text(texts))
                    .font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
            Button(label) {
                if desktop.deletesFiles && !asked {
                    asked = true
                    return
                }
                (asked, busy) = (false, true)
                Task {
                    await model.desktop(desktop, of: item, adds: !desktop.added)
                    busy = false
                }
            }
            .accessibilityLabel(texts.fill("Item_Name", label, desktop.name))
        }
        // What comes may take a while.
        .disabled(busy)
    }
}

private func sizeText(_ bytes: Int64) -> String {
    ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
}

/// The features of a system: those that are on this computer, or every one that a search finds.
private struct FeatureSections: View {
    /// How many rows are drawn at once, and more each time the user asks.
    private static let page = 100

    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let features: Features
    @State private var search = ""
    @State private var most = FeatureSections.page
    @State private var busy = false

    var body: some View {
        let texts = model.texts
        let found = features.found(search)
        let shown = found.prefix(most)
        Section {
            OptionRows(item: item, options: features.options)
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(texts["Offline_Title"])
                    Words(features.offline.text(texts, size: sizeText)).font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                Switch(texts["Offline_Title"], on: features.offline.on) { await model.useOffline($0, of: item) }
                    .labelsHidden()
            }
            LabeledContent(texts["Features_Always"], value: sizeText(features.always))
            LabeledContent(texts["Features_Shared"], value: sizeText(features.shared))
            if features.hasUnchosen {
                Button(texts["Features_RemoveUnchosen"]) {
                    busy = true
                    Task {
                        await model.removeUnchosen(of: item)
                        busy = false
                    }
                }
                .disabled(busy)
            }
        } header: {
            Heading(title: texts["Features_Title"], text: texts["Features_Text"])
        }
        Section {
            TextField(texts["Features_Search"], text: $search, prompt: Text(texts["Features_Search"]))
                .labelsHidden()
                .onChange(of: search) { _ in most = Self.page }
            if found.isEmpty && !search.isEmpty {
                Words(texts["Features_None"]).foregroundStyle(.secondary)
            }
            ForEach(shown, id: \.name) { FeatureRow(item: item, feature: $0) }
            if shown.count < found.count {
                Button(texts["Features_More"]) { most += Self.page }
            }
        } footer: {
            Words(texts.fill("Features_Count", String(shown.count), String(found.count)))
                .font(.callout).foregroundStyle(.secondary)
        }
    }
}

private struct FeatureRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let feature: Feature
    @State private var busy = false

    var body: some View {
        let texts = model.texts
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: feature.name)
                Words(feature.text(texts, date: Self.date)).font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
            if feature.size > 0 {
                Text(verbatim: sizeText(feature.size)).foregroundStyle(.secondary)
            }
            if feature.offersAdd {
                button(texts["Feature_Add"], tip: texts.fill("Feature_Comes", sizeText(feature.comes)), adds: true)
            }
            if feature.offersRemove {
                button(texts["Feature_Remove"], tip: texts.fill("Feature_Frees", sizeText(feature.frees)), adds: false)
            }
        }
        // What comes may take a while.
        .disabled(busy)
    }

    private func button(_ label: String, tip: String, adds: Bool) -> some View {
        Button(label) {
            busy = true
            Task {
                await model.feature(feature.name, of: item, adds: adds)
                busy = false
            }
        }
        .help(tip)
        .accessibilityLabel(model.texts.fill("Item_Name", label, feature.name))
    }

    /// A day such as "2026-12-27" as the user's locale writes it.
    private static func date(_ day: String) -> String {
        let read = DateFormatter()
        read.locale = Locale(identifier: "en_US_POSIX")
        read.dateFormat = "yyyy-MM-dd"
        guard let date = read.date(from: day) else { return day }
        return DateFormatter.localizedString(from: date, dateStyle: .short, timeStyle: .none)
    }
}

private struct Heading: View {
    let title: String
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).accessibilityAddTraits(.isHeader)
            Words(text)
                .font(.callout)
                .fontWeight(.regular)
                .foregroundStyle(.secondary)
        }
    }
}

/// A switch that shows `on`, asks for a change when the user turns it, and goes back when the
/// change was refused.
private struct Switch: View {
    @EnvironmentObject private var model: SettingsModel
    let name: String
    let on: Bool
    let turn: (Bool) async -> Void
    @State private var shown: Bool

    init(_ name: String, on: Bool, turn: @escaping (Bool) async -> Void) {
        self.name = name
        self.on = on
        self.turn = turn
        _shown = State(initialValue: on)
    }

    var body: some View {
        Toggle(name, isOn: Binding(get: { shown }, set: { new in
            shown = new
            Task { await turn(new) }
        }))
        .toggleStyle(.switch)
        .onChange(of: on) { shown = $0 }
        .onChange(of: model.refusals) { _ in shown = on }
    }
}

/// A setting that is typed.
private struct TextRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let setting: Setting
    @State private var typed: String
    @FocusState private var typing: Bool

    init(item: Item, setting: Setting) {
        self.item = item
        self.setting = setting
        _typed = State(initialValue: setting.value)
    }

    var body: some View {
        TextField(setting.title(model.texts), text: $typed)
            .focused($typing)
            // The text counts once the user is done with it: at Return, or on leaving it.
            .onSubmit { set() }
            .onChange(of: typing) { if !$0 { set() } }
            .onChange(of: setting.value) { typed = $0 }
            .onChange(of: model.refusals) { _ in typed = setting.value }
        if setting.needsUser {
            HStack {
                Words(model.texts["User_None"]).font(.callout).foregroundStyle(.secondary)
                Spacer()
                Button(model.texts["User_SetUp"]) { Task { await model.setUpUser(of: item) } }
            }
        }
    }

    private func set() {
        let typed = self.typed
        Task { await model.set(setting, of: item, to: typed) }
    }
}

private struct PortRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let port: GuestPort
    @State private var typed: String
    @FocusState private var typing: Bool

    init(item: Item, port: GuestPort) {
        self.item = item
        self.port = port
        _typed = State(initialValue: String(port.hostPort))
    }

    var body: some View {
        let texts = model.texts
        let title = port.title(texts)
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Words(port.text(texts)).font(.callout).foregroundStyle(.secondary)
                if let warning = port.warning(texts) {
                    Words(warning).font(.callout).foregroundStyle(.orange)
                }
            }
            Spacer()
            TextField(texts.fill("Item_Name", texts["Port_Host"], title), text: $typed)
                .labelsHidden()
                .textFieldStyle(.roundedBorder)
                .multilineTextAlignment(.trailing)
                .frame(width: 72)
                .help(texts["Port_Host"])
                .focused($typing)
                // The number counts once the user is done with it: at Return, or on leaving it.
                .onSubmit { move() }
                .onChange(of: typing) { if !$0 { move() } }
            Switch(title, on: port.open) { await model.open(port, of: item, $0) }
                .labelsHidden()
        }
        .disabled(!port.changeable)
        .onChange(of: port.hostPort) { typed = String($0) }
        .onChange(of: model.refusals) { _ in typed = String(port.hostPort) }
    }

    private func move() {
        let typed = self.typed
        Task { await model.move(port, of: item, to: typed) }
    }
}

private struct ShareRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let share: Share

    var body: some View {
        Switch(model.texts["Share_\(share.name)"], on: share.on) {
            await model.share(share.name, with: item, $0)
        }
    }
}

private struct FolderRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item
    let folder: String

    var body: some View {
        let remove = model.texts["Folder_Remove"]
        HStack {
            Text(verbatim: folder).lineLimit(1).truncationMode(.middle).help(folder)
            Spacer()
            Button(remove) { Task { await model.share(folder, with: item, false) } }
                .accessibilityLabel(model.texts.fill("Item_Name", remove, folder))
        }
    }
}
