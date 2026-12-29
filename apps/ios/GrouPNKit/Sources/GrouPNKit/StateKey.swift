import Foundation
import MobileCore
import Security

/// What the Keychain says about the key of the state.
enum KeyAnswer: Equatable {
    case found(Data)
    /// The iPhone wasn't unlocked since it started.
    case locked
    case missing
    case failed(OSStatus)
}

protocol Keyring: Sendable {
    func read() -> KeyAnswer
    /// Makes a key where there is none, and reads it back.
    func make() -> KeyAnswer
}

/// The key in the Keychain, for this device only: iOS leaves such an item out of what a backup can
/// restore elsewhere.
struct Keychain: Keyring {
    private var item: [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: "tech.mehran.groupn.state",
            kSecAttrAccount: "key",
            kSecAttrAccessGroup: Shared.group,
            kSecAttrSynchronizable: false,
        ]
    }

    func read() -> KeyAnswer {
        var query = item
        query[kSecReturnData] = true
        var found: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &found)
        switch status {
        case errSecSuccess: return (found as? Data).map(KeyAnswer.found) ?? .failed(errSecInternalError)
        case errSecInteractionNotAllowed: return .locked
        case errSecItemNotFound: return .missing
        default: return .failed(status)
        }
    }

    func make() -> KeyAnswer {
        var key = Data(count: Int(stateKeyLength()))
        let status = key.withUnsafeMutableBytes { bytes in
            bytes.baseAddress.map { SecRandomCopyBytes(kSecRandomDefault, bytes.count, $0) } ?? errSecParam
        }
        guard status == errSecSuccess else { return .failed(status) }
        var added = item
        added[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        added[kSecValueData] = key
        let outcome = SecItemAdd(added as CFDictionary, nil)
        guard outcome == errSecSuccess || outcome == errSecDuplicateItem else {
            return outcome == errSecInteractionNotAllowed ? .locked : .failed(outcome)
        }
        return read()
    }
}

/// The folders of the state, and the way in: which key fits, and what to do when none does.
struct StateDoor: Sendable {
    /// In the app group: the sealed state.
    let state: URL
    /// The extension's own, for the lock.
    let own: URL
    let keyring: any Keyring

    static func system() throws -> Self {
        let own = try FileManager.default.url(
            for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        return Self(state: try Shared.folder().appending(path: "State"), own: own, keyring: Keychain())
    }

    /// Finds the key. A state is taken for a new device's only when the iPhone is unlocked, there
    /// is no key, and there is no state either.
    func find() -> Result<SealedState, Failure> {
        do {
            guard try isUnlocked() else { return .failure(.locked) }
            var answer = keyring.read()
            if answer == .missing {
                guard try !hasSealedState(stateDir: state.path) else {
                    return .failure(.unopenable("its key is not on this iPhone"))
                }
                answer = keyring.make()
            }
            return switch answer {
            case let .found(key): .success(SealedState(stateDir: state.path, lockDir: own.path, key: key))
            case .locked: .failure(.locked)
            case .missing: .failure(.failed("the Keychain did not keep the key"))
            case let .failed(status): .failure(.failed("the Keychain answered \(status)"))
            }
        } catch {
            return .failure(.failed("\(error)"))
        }
    }

    func startOver() throws { try MobileCore.startOver(stateDir: state.path, lockDir: own.path) }

    /// Whether the iPhone was unlocked since it started, asked of a file with the state's own
    /// protection, so that a wrong word of the Keychain is not believed alone.
    private func isUnlocked() throws -> Bool {
        let files = FileManager.default
        let protection = FileProtectionType.completeUntilFirstUserAuthentication
        if !files.fileExists(atPath: state.path) {
            try files.createDirectory(
                at: state, withIntermediateDirectories: true, attributes: [.protectionKey: protection])
        }
        var folder = state
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? folder.setResourceValues(values)

        let probe = state.appending(path: "unlocked")
        do {
            if files.fileExists(atPath: probe.path) {
                _ = try Data(contentsOf: probe)
            } else {
                try Data("GrouPN".utf8).write(to: probe, options: .completeFileProtectionUntilFirstUserAuthentication)
            }
            return true
        } catch let error as CocoaError where [.fileReadNoPermission, .fileWriteNoPermission].contains(error.code) {
            return false
        }
    }
}

extension Failure {
    init(_ error: any Error) {
        self = switch error {
        case let failure as Failure: failure
        case let error as CoreError: .core(error)
        case OpenError.Busy: .busy
        case OpenError.Locked: .locked
        case let OpenError.Unopenable(reason): .unopenable(reason)
        case let OpenError.Failed(reason): .failed(reason)
        default: .failed("\(error)")
        }
    }
}
