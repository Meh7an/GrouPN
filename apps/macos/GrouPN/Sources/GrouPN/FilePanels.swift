import AppKit
import GrouPNCore
import UniformTypeIdentifiers

/// Picks a rules file with an open panel, as a sheet on the GrouPN window.
struct RulesFilePicker: FilePicker {
    func pick() async -> PickedFile? {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.plainText]
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        guard await run(panel) == .OK, let url = panel.url else { return nil }
        // A picked file outside the app's reach needs its security scope while it is read.
        let scoped = url.startAccessingSecurityScopedResource()
        defer {
            if scoped {
                url.stopAccessingSecurityScopedResource()
            }
        }
        return PickedFile.read(url, limit: RulesModel.maxFileBytes + 1)
    }
}

/// Saves exported files: one with a save panel, which asks before replacing a file, or several
/// into a folder picked with an open panel.
struct ExportedFileSaver: FileSaver {
    func save(_ file: ExportedFile) async -> SaveResult {
        let panel = NSSavePanel()
        let name = (file.name as NSString).lastPathComponent
        panel.nameFieldStringValue = name
        if let type = UTType(filenameExtension: (name as NSString).pathExtension) {
            panel.allowedContentTypes = [type]
        }
        guard await run(panel) == .OK, let url = panel.url else { return .cancelled }
        do {
            try file.content.write(to: url, options: .atomic)
            return .saved
        } catch {
            return .failed
        }
    }

    func saveIntoFolder(_ files: [ExportedFile]) async -> SaveResult {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = Strings.adminChooseFolder
        guard await run(panel) == .OK, let folder = panel.url else { return .cancelled }
        let targets = files.map { file in
            folder.appending(path: (file.name as NSString).lastPathComponent)
        }
        let manager = FileManager.default
        if targets.contains(where: { manager.fileExists(atPath: $0.path(percentEncoded: false)) }) {
            return .exists
        }
        do {
            for (file, url) in zip(files, targets) {
                try file.content.write(to: url, options: .withoutOverwriting)
            }
            return .saved
        } catch {
            return .failed
        }
    }
}

/// Runs a panel as a sheet on the GrouPN window, which every caller is a page of, even when
/// another app is in front (M6.2). Only with no window at all does it run on its own.
@MainActor
private func run(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
    guard let window = WindowFronting.shared.mainWindow else {
        return panel.runModal()
    }
    window.makeKeyAndOrderFront(nil)
    return await withCheckedContinuation { continuation in
        panel.beginSheetModal(for: window) { response in
            continuation.resume(returning: response)
        }
    }
}
