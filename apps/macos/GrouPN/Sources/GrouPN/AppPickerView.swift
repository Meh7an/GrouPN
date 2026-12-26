import AppKit
import GrouPNCore
import SwiftUI
import UniformTypeIdentifiers

/// The apps on this Mac: the Applications folders, the running apps, and Browse…. A rule names
/// an app by its bundle id, which survives an update or a move; a program with no bundle is
/// named by its path.
@MainActor
final class WorkspaceAppCatalog: AppCatalog {
    /// The folders the picker lists, with one level of subfolders (Utilities, a vendor's folder).
    nonisolated private static let folders = [
        "/Applications",
        "/System/Applications",
        FileManager.default.homeDirectoryForCurrentUser.appending(path: "Applications")
            .path(percentEncoded: false),
    ]

    /// Rule rows ask on every redraw; LaunchServices is asked once per id.
    private var found: [String: AppInfo?] = [:]

    func list() async -> [AppInfo] {
        let installed = await Task.detached(priority: .userInitiated) {
            Self.installed()
        }.value
        var byId: [String: AppInfo] = [:]
        for app in installed where byId[app.id] == nil {
            byId[app.id] = app
        }
        for app in Self.running() {
            var listed = byId[app.id] ?? app
            listed.isRunning = true
            byId[app.id] = listed
        }
        return Array(byId.values)
    }

    func find(_ id: String) -> AppInfo? {
        if let known = found[id] {
            return known
        }
        let url: URL? =
            if id.hasPrefix("/") {
                FileManager.default.fileExists(atPath: id) ? URL(filePath: id) : nil
            } else {
                NSWorkspace.shared.urlForApplication(withBundleIdentifier: id)
            }
        let app = url.map { Self.info($0, id: id) }
        found[id] = app
        return app
    }

    func browse() async -> AppInfo? {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.applicationBundle, .unixExecutable]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.directoryURL = URL(filePath: "/Applications")
        panel.prompt = Strings.appBrowsePrompt
        guard await run(panel) == .OK, let url = panel.url else { return nil }
        return Self.info(url, id: nil)
    }

    /// An app's name, as Finder shows it, and its id: the bundle id, else the path.
    nonisolated private static func info(_ url: URL, id: String?) -> AppInfo {
        // A bundle's URL is a folder's, whose path ends in "/"; the agent's paths do not.
        var path = url.path(percentEncoded: false)
        while path.count > 1 && path.hasSuffix("/") {
            path.removeLast()
        }
        var name = FileManager.default.displayName(atPath: path)
        if name.hasSuffix(".app") {
            name = String(name.dropLast(4))
        }
        let bundleId = url.pathExtension == "app" ? Bundle(url: url)?.bundleIdentifier : nil
        return AppInfo(id: id ?? bundleId ?? path, name: name, path: path)
    }

    nonisolated private static func installed() -> [AppInfo] {
        let manager = FileManager.default
        var apps: [AppInfo] = []
        func scan(_ folder: URL, depth: Int) {
            guard
                let items = try? manager.contentsOfDirectory(
                    at: folder,
                    includingPropertiesForKeys: [.isDirectoryKey],
                    options: [.skipsHiddenFiles]
                )
            else { return }
            for item in items {
                if item.pathExtension == "app" {
                    apps.append(info(item, id: nil))
                } else if depth > 0,
                    (try? item.resourceValues(forKeys: [.isDirectoryKey]))?.isDirectory == true
                {
                    scan(item, depth: depth - 1)
                }
            }
        }
        for folder in folders {
            scan(URL(filePath: folder), depth: 1)
        }
        return apps
    }

    /// The running apps a person starts: macOS's own helpers under /System/Library and
    /// /System/Volumes (the AirPlay agent, the accessibility server) are left out.
    private static func running() -> [AppInfo] {
        NSWorkspace.shared.runningApplications.compactMap { app in
            guard app.activationPolicy != .prohibited, let url = app.bundleURL ?? app.executableURL
            else { return nil }
            let path = url.path(percentEncoded: false)
            if path.hasPrefix("/System/Library/") || path.hasPrefix("/System/Volumes/") {
                return nil
            }
            var info = info(url, id: nil)
            if let name = app.localizedName, !name.isEmpty {
                info.name = name
            }
            return info
        }
    }
}

/// An app's icon from the workspace, a generic one for an app not on this Mac.
struct AppIcon: View {
    let path: String?
    var size: CGFloat = 24

    var body: some View {
        Image(nsImage: icon)
            .resizable()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }

    private var icon: NSImage {
        if let path {
            return NSWorkspace.shared.icon(forFile: path)
        }
        return NSWorkspace.shared.icon(for: .application)
    }
}

/// The Add an App Rule sheet: search, the apps on this Mac with their icons and where they are,
/// Browse…, the list to add to, and the hub an always rule goes through.
struct AppPickerSheet: View {
    @Bindable var picker: AppPickerModel
    let save: () async -> Bool

    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SheetTitle(text: Strings.appPickerTitle)
            if let error = picker.saveError {
                Banner(text: error, kind: .error)
            }
            AppChooser(picker: picker)
            VStack(alignment: .leading, spacing: 4) {
                Text(Strings.ruleListLabel)
                    .font(.headline)
                Picker(Strings.ruleListLabel, selection: $picker.list) {
                    ForEach(RuleEditor.lists, id: \.self) { list in
                        Text(RuleEditor.choiceName(of: list)).tag(list)
                    }
                }
                .pickerStyle(.radioGroup)
                .labelsHidden()
                .accessibilityLabel(Strings.ruleListLabel)
            }
            if let through = picker.through {
                ThroughField(through: through) { picker.through?.chosen = $0 }
            }
            SheetButtons {
                Button(Strings.cancel, role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(picker.isSaving)
                Button(picker.addLabel, action: submit)
                    .keyboardShortcut(.defaultAction)
                    .prominentButton()
                    .disabled(!picker.canAdd)
            }
        }
        .padding(20)
        .frame(width: Layout.sheetWidth)
        .interactiveDismissDisabled(picker.isSaving)
    }

    private func submit() {
        Task {
            if await save() {
                dismiss()
            }
        }
    }
}

/// Search, the apps on this Mac and Browse…, with the hint under them: what the sheets for an app
/// rule and for an app's own adapters start with.
struct AppChooser: View {
    @Bindable var picker: AppPickerModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GlassSearchField(prompt: Strings.appSearchLabel, text: $picker.query)
            list
            HStack {
                Button(Strings.appBrowse) {
                    Task {
                        if let chosen = await picker.browse() {
                            AccessibilityNotification.Announcement(chosen).post()
                        }
                    }
                }
                Spacer()
            }
            if let hint = picker.hint {
                Text(hint)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .task { await picker.loadOnce() }
    }

    @ViewBuilder private var list: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(Strings.appsOnDevice)
                .font(.headline)
            Group {
                if picker.isLoading {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(Strings.appsLoading).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if picker.isNoneFound {
                    empty(Strings.appsNoneFound)
                } else if picker.isNoMatch {
                    empty(picker.noMatchText)
                } else {
                    List(picker.shown, selection: $picker.chosen) { app in
                        AppPickerRow(app: app, line: picker.line(app))
                            .tag(app)
                            .selectionDisabled(picker.isTaken(app))
                    }
                    .listStyle(.bordered)
                    .accessibilityLabel(Strings.appsOnDevice)
                }
            }
            .frame(height: 220)
        }
    }

    /// "No app matches …" or "No apps found", with the way to Browse….
    private func empty(_ title: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.headline)
            Text(Strings.appNoMatchHint)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(12)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .announced(title)
    }
}

/// One app in the picker: its icon, name and where it is (or why it is special).
private struct AppPickerRow: View {
    let app: AppInfo
    let line: String

    var body: some View {
        HStack(spacing: 8) {
            AppIcon(path: app.path)
            VStack(alignment: .leading, spacing: 1) {
                Text(app.name)
                Text(line)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(app.name) + Text(", ") + Text(line))
    }
}
