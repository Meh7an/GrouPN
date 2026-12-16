using System.Buffers.Binary;
using System.Text;
using GrouPN.ViewModels.Rules;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class ShortcutTargetTests
{
    private const uint HasLinkInfo = 0x2;
    private const uint HasName = 0x4;
    private const uint IsUnicode = 0x80;

    /// <summary>A shortcut's header with <paramref name="flags"/>, as [MS-SHLLINK] lays it out.</summary>
    private static List<byte> Header(uint flags)
    {
        var header = new byte[0x4C];
        BinaryPrimitives.WriteUInt32LittleEndian(header, 0x4C);
        BinaryPrimitives.WriteUInt32LittleEndian(header.AsSpan(0x14), flags);
        return [.. header];
    }

    private static void AddUInt32(List<byte> bytes, uint value)
    {
        var buffer = new byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(buffer, value);
        bytes.AddRange(buffer);
    }

    /// <summary>A LinkInfo with only the ANSI local base path and an empty suffix.</summary>
    private static byte[] AnsiLinkInfo(string path)
    {
        var info = new List<byte>();
        var basePath = Encoding.Latin1.GetBytes(path + "\0");
        var baseOffset = 0x1Cu;
        var suffixOffset = baseOffset + (uint)basePath.Length;
        var size = suffixOffset + 1;
        AddUInt32(info, size);
        AddUInt32(info, 0x1C);
        AddUInt32(info, 0x1);
        AddUInt32(info, 0);
        AddUInt32(info, baseOffset);
        AddUInt32(info, 0);
        AddUInt32(info, suffixOffset);
        info.AddRange(basePath);
        info.Add(0);
        return [.. info];
    }

    private static void AddName(List<byte> bytes, string name)
    {
        bytes.AddRange(BitConverter.GetBytes((ushort)name.Length));
        bytes.AddRange(Encoding.Unicode.GetBytes(name));
    }

    [TestMethod]
    public void A_shortcut_with_link_info_gives_its_local_path()
    {
        var link = Header(HasLinkInfo | HasName | IsUnicode);
        link.AddRange(AnsiLinkInfo(@"C:\Tools\putty.exe"));
        AddName(link, "PuTTY");
        AddUInt32(link, 0);

        Assert.AreEqual(@"C:\Tools\putty.exe", ShortcutTarget.Read([.. link]));
    }

    [TestMethod]
    public void A_shortcut_without_link_info_gives_its_environment_target()
    {
        var link = Header(HasName | IsUnicode);
        AddName(link, "Firefox");
        AddUInt32(link, 0x314);
        AddUInt32(link, 0xA0000001);
        link.AddRange(new byte[260]);
        var target = Encoding.Unicode.GetBytes(@"%ProgramFiles%\Mozilla Firefox\firefox.exe");
        var unicode = new byte[520];
        target.CopyTo(unicode, 0);
        link.AddRange(unicode);
        AddUInt32(link, 0);

        Assert.AreEqual(
            @"%ProgramFiles%\Mozilla Firefox\firefox.exe",
            ShortcutTarget.Read([.. link]));
    }

    [TestMethod]
    public void An_advertised_shortcut_or_other_bytes_give_nothing()
    {
        var advertised = Header(HasName | IsUnicode);
        AddName(advertised, "Office");
        AddUInt32(advertised, 0);

        Assert.IsNull(ShortcutTarget.Read([.. advertised]));
        Assert.IsNull(ShortcutTarget.Read(Encoding.ASCII.GetBytes("not a shortcut at all")));
        Assert.IsNull(ShortcutTarget.Read([.. Header(HasLinkInfo)]));
    }
}
