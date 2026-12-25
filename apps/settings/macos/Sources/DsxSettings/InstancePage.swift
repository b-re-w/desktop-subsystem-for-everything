import AppKit
import DsxSettingsCore
import SwiftUI

/// The page of one system: its settings, its ports at the host's localhost, and its shared folders.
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
            Section {
                ForEach(instance.options, id: \.name) { setting in
                    if setting.switch {
                        Switch(setting.title(texts), on: setting.value == "on") {
                            await model.turn(setting, of: item, $0)
                        }
                    } else {
                        TextRow(item: item, setting: setting)
                    }
                }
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
