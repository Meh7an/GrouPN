/// Writes the SSH wire encoding (RFC 4251): big-endian integers and length-prefixed strings.
public struct SshWriter: Sendable {
    public private(set) var bytes: [UInt8] = []

    public init() {}

    public func byte(_ value: UInt8) -> SshWriter {
        raw([value])
    }

    public func raw(_ data: some Sequence<UInt8>) -> SshWriter {
        var copy = self
        copy.bytes.append(contentsOf: data)
        return copy
    }

    public func uint32(_ value: UInt32) -> SshWriter {
        raw([24, 16, 8, 0].map { UInt8(truncatingIfNeeded: value >> $0) })
    }

    public func string(_ data: [UInt8]) -> SshWriter {
        uint32(UInt32(data.count)).raw(data)
    }

    public func string(_ text: String) -> SshWriter {
        string(Array(text.utf8))
    }
}

/// A short or malformed SSH message.
public struct SshFormatError: Error, Equatable {
    public let message: String
}

/// Reads the SSH wire encoding.
public struct SshReader {
    private let bytes: [UInt8]
    private var offset = 0

    public init(_ bytes: [UInt8]) {
        self.bytes = bytes
    }

    public var atEnd: Bool {
        offset == bytes.count
    }

    public mutating func byte() throws(SshFormatError) -> UInt8 {
        try take(1)[0]
    }

    public mutating func uint32() throws(SshFormatError) -> UInt32 {
        try take(4).reduce(0) { $0 << 8 | UInt32($1) }
    }

    public mutating func string() throws(SshFormatError) -> [UInt8] {
        let length = try uint32()
        guard length <= bytes.count - offset else {
            throw SshFormatError(message: "An SSH string runs past the end of its message.")
        }
        return try take(Int(length))
    }

    public mutating func text() throws(SshFormatError) -> String {
        String(decoding: try string(), as: UTF8.self)
    }

    private mutating func take(_ count: Int) throws(SshFormatError) -> [UInt8] {
        guard count <= bytes.count - offset else {
            throw SshFormatError(message: "An SSH message ended early.")
        }
        let taken = Array(bytes[offset..<offset + count])
        offset += count
        return taken
    }
}
