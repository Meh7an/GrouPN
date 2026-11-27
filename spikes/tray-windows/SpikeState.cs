namespace TraySpike;

/// <summary>
/// The simulated connection state that the tray icon, its menu, the popup and the main window
/// all render. It is only touched on the UI thread.
/// </summary>
public sealed class SpikeState
{
    public const string ProductName = "GrouPN";

    public static readonly IReadOnlyList<string> Profiles = ["lan", "internet", "full"];

    public bool Connected { get; private set; }

    public string Profile { get; private set; } = Profiles[0];

    public bool AutoFlip { get; private set; } = true;

    public int AutoFlips { get; private set; }

    public FrontingCount MainFronting { get; } = new();

    public FrontingCount PopupFronting { get; } = new();

    public string Summary => Connected ? $"Connected ({Profile})" : "Disconnected";

    public event EventHandler? Changed;

    public void SetConnected(bool connected)
    {
        Connected = connected;
        RaiseChanged();
    }

    public void ToggleConnected() => SetConnected(!Connected);

    public void SetProfile(string profile)
    {
        Profile = profile;
        RaiseChanged();
    }

    public void SetAutoFlip(bool autoFlip)
    {
        AutoFlip = autoFlip;
        RaiseChanged();
    }

    public void OnAutoFlipTick()
    {
        if (!AutoFlip)
        {
            return;
        }
        AutoFlips++;
        ToggleConnected();
    }

    public void RecordFronting(FrontingCount count, bool inFront)
    {
        count.Record(inFront);
        RaiseChanged();
    }

    private void RaiseChanged() => Changed?.Invoke(this, EventArgs.Empty);
}

/// <summary>How many times a window was opened, and how many of those ended in front.</summary>
public sealed class FrontingCount
{
    public int Opens { get; private set; }

    public int InFront { get; private set; }

    public void Record(bool inFront)
    {
        Opens++;
        if (inFront)
        {
            InFront++;
        }
    }

    public override string ToString() => $"{InFront} of {Opens}";
}
