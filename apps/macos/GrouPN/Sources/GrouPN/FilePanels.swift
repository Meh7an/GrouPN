import AppKit
import GrouPNCore
import UniformTypeIdentifiers

/// Picks a rules file with an open panel, as a sheet on the window in front.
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

/// Saves an exported file with a save panel, which asks before replacing a file.
struct ExportedFileSaver: FileSaver {
    func save(_ file: ExportedFile) async -> SaveResult {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = (file.name as NSString).lastPathComponent
        panel.allowedContentTypes = [.plainText]
        guard await run(panel) == .OK, let url = panel.url else { return .cancelled }
        do {
            try file.content.write(to: url, options: .atomic)
            return .saved
        } catch {
            return .failed
        }
    }
}

/// Runs a panel as a sheet on the key window, or on its own when no window is in front.
@MainActor
private func run(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
    guard let window = NSApp.keyWindow else {
        return panel.runModal()
    }
    return await withCheckedContinuation { continuation in
        panel.beginSheetModal(for: window) { response in
            continuation.resume(returning: response)
        }
    }
}
