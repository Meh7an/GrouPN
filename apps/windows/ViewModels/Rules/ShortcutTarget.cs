using System.Buffers.Binary;
using System.Text;

namespace GrouPN.ViewModels.Rules;

/// <summary>
/// Reads the program a Windows shortcut (.lnk) starts, from the file's bytes as [MS-SHLLINK]
/// lays them out, so the app picker needs no COM (the released app is trimmed, which leaves
/// built-in COM interop out). Installer-advertised shortcuts name no path and give null.
/// </summary>
public static class ShortcutTarget
{
    private const int HeaderSize = 0x4C;
    private const uint HasTargetIdList = 0x1;
    private const uint HasLinkInfo = 0x2;
    private const uint HasName = 0x4;
    private const uint HasRelativePath = 0x8;
    private const uint HasWorkingDir = 0x10;
    private const uint HasArguments = 0x20;
    private const uint HasIconLocation = 0x40;
    private const uint IsUnicode = 0x80;
    private const uint ForceNoLinkInfo = 0x100;
    private const uint VolumeIdAndLocalBasePath = 0x1;
    private const uint EnvironmentBlock = 0xA0000001;
    private const int EnvironmentBlockSize = 0x314;
    private const int AnsiTargetLength = 260;

    /// <summary>The optional strings after LinkInfo, in file order.</summary>
    private static readonly uint[] StringFlags =
        [HasName, HasRelativePath, HasWorkingDir, HasArguments, HasIconLocation];

    /// <summary>
    /// The target's path, possibly holding variables such as %ProgramFiles%; null when the bytes
    /// are not a shortcut or it names no path.
    /// </summary>
    public static string? Read(ReadOnlySpan<byte> link)
    {
        try
        {
            return Parse(link);
        }
        catch (ArgumentOutOfRangeException)
        {
            return null;
        }
    }

    private static string? Parse(ReadOnlySpan<byte> link)
    {
        if (link.Length < HeaderSize
            || BinaryPrimitives.ReadUInt32LittleEndian(link) != HeaderSize)
        {
            return null;
        }
        var flags = BinaryPrimitives.ReadUInt32LittleEndian(link[0x14..]);
        var at = HeaderSize;
        if ((flags & HasTargetIdList) != 0)
        {
            at += 2 + BinaryPrimitives.ReadUInt16LittleEndian(link[at..]);
        }
        string? local = null;
        if ((flags & HasLinkInfo) != 0 && (flags & ForceNoLinkInfo) == 0)
        {
            var size = (int)BinaryPrimitives.ReadUInt32LittleEndian(link[at..]);
            local = LocalPath(link.Slice(at, size));
            at += size;
        }
        foreach (var flag in StringFlags)
        {
            if ((flags & flag) != 0)
            {
                var count = BinaryPrimitives.ReadUInt16LittleEndian(link[at..]);
                at += 2 + (count * ((flags & IsUnicode) != 0 ? 2 : 1));
            }
        }
        return local ?? EnvironmentTarget(link[at..]);
    }

    /// <summary>The LinkInfo's local base path and common suffix, Unicode when it has them.</summary>
    private static string? LocalPath(ReadOnlySpan<byte> info)
    {
        var header = BinaryPrimitives.ReadUInt32LittleEndian(info[4..]);
        var infoFlags = BinaryPrimitives.ReadUInt32LittleEndian(info[8..]);
        if ((infoFlags & VolumeIdAndLocalBasePath) == 0)
        {
            return null;
        }
        if (header >= 0x24)
        {
            var baseOffset = (int)BinaryPrimitives.ReadUInt32LittleEndian(info[0x1C..]);
            var suffixOffset = (int)BinaryPrimitives.ReadUInt32LittleEndian(info[0x20..]);
            if (baseOffset > 0)
            {
                var suffix = suffixOffset > 0 ? Unicode(info[suffixOffset..]) : "";
                return Unicode(info[baseOffset..]) + suffix;
            }
        }
        var ansiBase = (int)BinaryPrimitives.ReadUInt32LittleEndian(info[0x10..]);
        var ansiSuffix = (int)BinaryPrimitives.ReadUInt32LittleEndian(info[0x18..]);
        return Ansi(info[ansiBase..]) + (ansiSuffix > 0 ? Ansi(info[ansiSuffix..]) : "");
    }

    /// <summary>The environment-variable block's target, for a shortcut without LinkInfo.</summary>
    private static string? EnvironmentTarget(ReadOnlySpan<byte> extra)
    {
        while (extra.Length >= 8)
        {
            var size = (int)BinaryPrimitives.ReadUInt32LittleEndian(extra);
            if (size < 8 || size > extra.Length)
            {
                return null;
            }
            var signature = BinaryPrimitives.ReadUInt32LittleEndian(extra[4..]);
            if (signature == EnvironmentBlock && size == EnvironmentBlockSize)
            {
                var unicode = Unicode(extra[(8 + AnsiTargetLength)..size]);
                return unicode.Length > 0 ? unicode : Ansi(extra[8..(8 + AnsiTargetLength)]);
            }
            extra = extra[size..];
        }
        return null;
    }

    private static string Unicode(ReadOnlySpan<byte> bytes)
    {
        var end = 0;
        while (end + 1 < bytes.Length && (bytes[end] != 0 || bytes[end + 1] != 0))
        {
            end += 2;
        }
        return Encoding.Unicode.GetString(bytes[..end]);
    }

    private static string Ansi(ReadOnlySpan<byte> bytes)
    {
        var end = bytes.IndexOf((byte)0);
        return Encoding.Latin1.GetString(end < 0 ? bytes : bytes[..end]);
    }
}
