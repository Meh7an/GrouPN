namespace TraySpike;

/// <summary>What the main page needs from the app, passed as its navigation parameter.</summary>
public sealed record SpikeContext(SpikeState State, TrayController Tray, Action Quit);
