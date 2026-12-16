using System.Collections.Concurrent;
using System.Diagnostics;
using System.Runtime.InteropServices;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Rules;
using Microsoft.UI;
using Microsoft.Windows.Storage.Pickers;

namespace GrouPN;

/// <summary>
/// The applications on this device for app rules: the Start menu's shortcuts resolved to their
/// executables, the processes running now, and an executable the user browses for. Names come
/// from the shortcut, else the file's description, else its name.
/// </summary>
internal sealed class AppCatalog(Func<WindowId> owner) : IAppCatalog
{
    private const uint QueryLimitedInformation = 0x1000;
    private const int MaxPath = 32768;

    /// <summary>
    /// Windows programs that shortcuts use to start something else (a control panel, a
    /// console): a rule for one would hold for everything it hosts.
    /// </summary>
    private static readonly HashSet<string> Hosts = new(StringComparer.OrdinalIgnoreCase)
    {
        "rundll32.exe", "control.exe", "mmc.exe", "explorer.exe",
    };

    private readonly ConcurrentDictionary<string, string> _names =
        new(StringComparer.OrdinalIgnoreCase);

    public Task<IReadOnlyList<AppCandidate>> ListAsync() => Task.Run(List);

    public async Task<AppCandidate?> BrowseAsync()
    {
        var picker = new FileOpenPicker(owner())
        {
            SuggestedStartLocation = PickerLocationId.ComputerFolder,
        };
        picker.FileTypeFilter.Add(".exe");
        var result = await picker.PickSingleFileAsync();
        return result is null ? null : Candidate(result.Path, running: false);
    }

    public AppCandidate? Describe(string path) =>
        File.Exists(path) ? Candidate(path, running: false) : null;

    private IReadOnlyList<AppCandidate> List()
    {
        var found = new Dictionary<string, AppCandidate>(StringComparer.OrdinalIgnoreCase);
        // A program several shortcuts start is named by its own description, not by one of them.
        var byPath = StartMenu().GroupBy(link => link.Path, StringComparer.OrdinalIgnoreCase);
        foreach (var shortcuts in byPath)
        {
            if (shortcuts.Count() == 1)
            {
                _names.TryAdd(shortcuts.Key, shortcuts.First().Name);
            }
            found.TryAdd(shortcuts.Key, Candidate(shortcuts.Key, running: false));
        }
        foreach (var path in Running())
        {
            found[path] = Candidate(path, running: true);
        }
        return [.. found.Values];
    }

    private AppCandidate Candidate(string path, bool running) =>
        new(path, NameOf(path), running, IsStoreApp(path));

    private string NameOf(string path) =>
        _names.GetOrAdd(path, static file =>
        {
            try
            {
                var description = FileVersionInfo.GetVersionInfo(file).FileDescription?.Trim();
                if (!string.IsNullOrEmpty(description))
                {
                    return description;
                }
            }
            catch (FileNotFoundException)
            {
                // A rule for a file that is gone keeps its file name.
            }
            return Path.GetFileNameWithoutExtension(file);
        });

    /// <summary>Store apps run from WindowsApps, in a folder named with their version.</summary>
    private static bool IsStoreApp(string path) =>
        path.Contains(@"\WindowsApps\", StringComparison.OrdinalIgnoreCase);

    /// <summary>Every Start menu shortcut, the machine's and the user's, that starts an .exe.</summary>
    private static IEnumerable<(string Path, string Name)> StartMenu()
    {
        var folders = new[]
        {
            Environment.GetFolderPath(Environment.SpecialFolder.CommonStartMenu),
            Environment.GetFolderPath(Environment.SpecialFolder.StartMenu),
        };
        foreach (var folder in folders.Where(Directory.Exists))
        {
            IEnumerable<string> links;
            try
            {
                links = Directory.EnumerateFiles(folder, "*.lnk", SearchOption.AllDirectories);
            }
            catch (UnauthorizedAccessException)
            {
                continue;
            }
            foreach (var link in links)
            {
                if (Target(link) is { } target)
                {
                    yield return (target, Path.GetFileNameWithoutExtension(link));
                }
            }
        }
    }

    private static string? Target(string link)
    {
        try
        {
            var target = ShortcutTarget.Read(File.ReadAllBytes(link));
            if (target is null)
            {
                return null;
            }
            var path = Environment.ExpandEnvironmentVariables(target);
            var usable = path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
                && !Hosts.Contains(Path.GetFileName(path))
                && File.Exists(path);
            return usable ? Path.GetFullPath(path) : null;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    /// <summary>
    /// The executables running now, outside Windows' own folder and this app; a process the
    /// app may not open is skipped.
    /// </summary>
    private static IEnumerable<string> Running()
    {
        var windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        var own = Environment.ProcessPath;
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var process in Process.GetProcesses())
        {
            using (process)
            {
                if (ImagePath(process.Id) is { } path
                    && !path.StartsWith(windows, StringComparison.OrdinalIgnoreCase)
                    && !string.Equals(path, own, StringComparison.OrdinalIgnoreCase)
                    && seen.Add(path))
                {
                    yield return path;
                }
            }
        }
    }

    private static string? ImagePath(int processId)
    {
        var handle = OpenProcess(QueryLimitedInformation, false, (uint)processId);
        if (handle == IntPtr.Zero)
        {
            return null;
        }
        try
        {
            var buffer = new char[MaxPath];
            var length = (uint)buffer.Length;
            return QueryFullProcessImageName(handle, 0, buffer, ref length)
                ? new string(buffer, 0, (int)length)
                : null;
        }
        finally
        {
            CloseHandle(handle);
        }
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint access, bool inherit, uint processId);

    [DllImport(
        "kernel32.dll",
        EntryPoint = "QueryFullProcessImageNameW",
        CharSet = CharSet.Unicode,
        SetLastError = true)]
    private static extern bool QueryFullProcessImageName(
        IntPtr process,
        uint flags,
        [Out] char[] name,
        ref uint size);

    [DllImport("kernel32.dll")]
    private static extern bool CloseHandle(IntPtr handle);
}
