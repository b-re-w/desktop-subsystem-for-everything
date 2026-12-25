import AppKit
import DsxSettingsCore
import SwiftUI

/// The installed systems beside the page of the chosen one.
struct SettingsWindow: View {
    @EnvironmentObject private var model: SettingsModel
    @State private var chosen: Item.ID?

    private var shown: Item? { model.item(chosen) ?? model.items.first }

    var body: some View {
        NavigationSplitView {
            List(selection: Binding(get: { shown?.id }, set: { chosen = $0 })) {
                Section(model.texts["List_Title"]) {
                    ForEach(model.items) { item in
                        ItemRow(item: item).tag(item.id)
                    }
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(alignment: .leading, spacing: 12) {
                    ForEach(model.updates, id: \.kind) { UpdateRow(update: $0) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
            }
            .navigationSplitViewColumnWidth(min: 200, ideal: 240)
        } detail: {
            VStack(spacing: 0) {
                if let notice = model.notice { Banner(text: notice) }
                if let refused = model.refused { Banner(text: refused) }
                if let item = shown {
                    InstancePage(item: item).id(item.id)
                } else {
                    Form {
                        if model.known { NoSystem() }
                    }
                    .formStyle(.grouped)
                }
            }
        }
        .onAppear { model.follow() }
        // Nothing is followed for a window in the Dock. A program that ended, as an update ends
        // it, is started again when the user comes back to the app.
        .onReceive(told(NSWindow.didMiniaturizeNotification)) { _ in model.rest() }
        .onReceive(told(NSWindow.didDeminiaturizeNotification)) { _ in model.follow() }
        .onReceive(told(NSApplication.didBecomeActiveNotification)) { _ in
            if NSApp.windows.contains(where: { $0.isVisible && !$0.isMiniaturized }) { model.follow() }
        }
    }

    private func told(_ name: Notification.Name) -> NotificationCenter.Publisher {
        NotificationCenter.default.publisher(for: name)
    }
}

private struct ItemRow: View {
    @EnvironmentObject private var model: SettingsModel
    let item: Item

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(item.instance.name)
            Text(item.instance.stateText(model.texts))
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

/// A subsystem's version, and the button that updates it.
private struct UpdateRow: View {
    @EnvironmentObject private var model: SettingsModel
    let update: Update

    var body: some View {
        let texts = model.texts
        let text = update.text(texts)
        let button = update.button(texts)
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: update.title)
            if !text.isEmpty { Words(text).font(.callout).foregroundStyle(.secondary) }
            Button(button) { Task { await model.update(update.kind) } }
                .disabled(update.isBusy)
                .accessibilityLabel(texts.fill("Item_Name", button, update.title))
        }
        // The focus stays on the button, so VoiceOver is told.
        .onChange(of: text) { if !$0.isEmpty { say($0) } }
    }
}

private struct NoSystem: View {
    @EnvironmentObject private var model: SettingsModel

    var body: some View {
        Section {
            Words(model.texts["List_Empty"])
            Text(verbatim: "dsl install").font(.body.monospaced()).textSelection(.enabled)
        }
    }
}

/// A text whose Korean words stay whole on screen; VoiceOver reads it as it is.
struct Words: View {
    private let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(verbatim: Texts.keepWords(text))
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityLabel(Text(verbatim: text))
    }
}

/// Something that went wrong. It takes no focus, so VoiceOver is told of it.
private struct Banner: View {
    let text: String

    var body: some View {
        Label {
            Words(text)
        } icon: {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(12)
        .background(.quaternary)
        .accessibilityElement(children: .combine)
        .onAppear { say(text) }
        .onChange(of: text) { say($0) }
    }
}

/// Has VoiceOver say something that took no focus.
@MainActor
private func say(_ words: String) {
    let element: NSResponder = NSApp.mainWindow ?? NSApp
    NSAccessibility.post(
        element: element, notification: .announcementRequested,
        userInfo: [
            .announcement: words,
            .priority: NSAccessibilityPriorityLevel.high.rawValue,
        ])
}
