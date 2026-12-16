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
    /// Creates each file readable by its owner alone, for files that hold a device's keys.
    var ownerOnly = false

    func save(_ file: ExportedFile) async -> SaveResult {
        let panel = NSSavePanel()
        let name = (file.name as NSString).lastPathComponent
        panel.nameFieldStringValue = name
        if let type = UTType(filenameExtension: (name as NSString).pathExtension) {
            panel.allowedContentTypes = [type]
        }
        guard await run(panel) == .OK, let url = panel.url else { return .cancelled }
        return write(file.content, to: url) ? .saved : .failed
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
        for (file, url) in zip(files, targets) where !write(file.content, to: url) {
            return .failed
        }
        return .saved
    }

    /// Creating the file with its mode leaves no moment in which a key file is readable by
    /// others, as writing it first and changing the mode after would.
    private func write(_ content: Data, to url: URL) -> Bool {
        let attributes: [FileAttributeKey: Any]? = ownerOnly ? [.posixPermissions: 0o600] : nil
        return FileManager.default.createFile(
            atPath: url.path(percentEncoded: false),
            contents: content,
            attributes: attributes
        )
    }
}

/// Runs a panel as a sheet on the GrouPN window, which every caller is a page of, even when
/// another app is in front (M6.2), or on the sheet the window shows, such as the app picker's.
/// Only with no window at all does it run on its own.
@MainActor
func run(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
    guard let main = WindowFronting.shared.mainWindow else {
        return panel.runModal()
    }
    let window = main.attachedSheet ?? main
    main.makeKeyAndOrderFront(nil)
    return await withCheckedContinuation { continuation in
        panel.beginSheetModal(for: window) { response in
            continuation.resume(returning: response)
        }
    }
}
