using System.Buffers.Binary;
using System.Text;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// Writes the SSH wire encoding (RFC 4251): big-endian integers and length-prefixed strings.
/// </summary>
public sealed class SshWriter
{
    private readonly MemoryStream _buffer = new();

    public SshWriter Byte(byte value)
    {
        _buffer.WriteByte(value);
        return this;
    }

    public SshWriter Raw(ReadOnlySpan<byte> bytes)
    {
        _buffer.Write(bytes);
        return this;
    }

    public SshWriter UInt32(uint value)
    {
        Span<byte> bytes = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(bytes, value);
        return Raw(bytes);
    }

    public SshWriter String(ReadOnlySpan<byte> bytes) => UInt32((uint)bytes.Length).Raw(bytes);

    public SshWriter String(string text) => String(Encoding.UTF8.GetBytes(text));

    public byte[] ToArray() => _buffer.ToArray();
}

/// <summary>
/// Reads the SSH wire encoding; a short or malformed input throws <see cref="FormatException"/>.
/// </summary>
public sealed class SshReader(ReadOnlyMemory<byte> bytes)
{
    private int _offset;

    public bool AtEnd => _offset == bytes.Length;

    public byte Byte() => Take(1).Span[0];

    public uint UInt32() => BinaryPrimitives.ReadUInt32BigEndian(Take(4).Span);

    public ReadOnlyMemory<byte> String()
    {
        var length = UInt32();
        if (length > bytes.Length - _offset)
        {
            throw new FormatException("An SSH string runs past the end of its message.");
        }
        return Take((int)length);
    }

    public string Text() => Encoding.UTF8.GetString(String().Span);

    private ReadOnlyMemory<byte> Take(int count)
    {
        if (count > bytes.Length - _offset)
        {
            throw new FormatException("An SSH message ended early.");
        }
        var taken = bytes.Slice(_offset, count);
        _offset += count;
        return taken;
    }
}
