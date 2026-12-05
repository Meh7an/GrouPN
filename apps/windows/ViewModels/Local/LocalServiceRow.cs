using GrouPN.Agent.V1;
using GrouPN.ViewModels.Lan;

namespace GrouPN.ViewModels.Local;

/// <summary>One service on this device's services page.</summary>
/// <param name="Index">Its place in the saved list, which every change sends whole.</param>
/// <param name="Detail">"UDP 27015 · Announced to peers".</param>
/// <param name="AccessibleName">The row as a screen reader says it.</param>
/// <param name="SwitchName">The announce switch's name: "Announce Game server to peers".</param>
/// <param name="OptionsName">The row's menu button: "More options for Game server".</param>
public sealed record LocalServiceRow(
    int Index,
    string Name,
    bool Announced,
    string Detail,
    string AccessibleName,
    string SwitchName,
    string OptionsName)
{
    public static LocalServiceRow From(LocalService local, int index)
    {
        var service = local.Service ?? new ServiceSpec();
        var endpoint = Endpoint(service.Transport, service.Port);
        var state = local.Announced ? Strings.AnnouncedToPeers : Strings.NotAnnounced;
        return new LocalServiceRow(
            index,
            service.Name,
            local.Announced,
            string.Join(Strings.LineSeparator, endpoint, state),
            string.Join(Strings.NameSeparator, service.Name, endpoint, state),
            Names.Format(Strings.AnnounceSwitchName, service.Name),
            Names.Format(Strings.ServiceOptions, service.Name));
    }

    /// <summary>"TCP 445".</summary>
    public static string Endpoint(Transport transport, uint port) =>
        Names.Format(Strings.ServicePort, LanText.TransportName(transport), port);
}
