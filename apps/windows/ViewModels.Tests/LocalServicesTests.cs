using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Local;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class LocalServicesTests
{
    private readonly FakeGateway _gateway = new();

    private async Task<LocalServicesViewModel> Loaded()
    {
        var model = new LocalServicesViewModel(_gateway);
        await model.LoadCommand.ExecuteAsync(null);
        return model;
    }

    private static Error Invalid(string message) =>
        new()
        {
            Server = new ApiError { Invalid = new ApiError.Types.Invalid { Message = message } },
        };

    [TestMethod]
    public async Task The_page_shows_each_service_with_the_designs_line()
    {
        var model = new LocalServicesViewModel(_gateway);
        Assert.AreEqual("This device's services", model.LinkLabel);
        Assert.IsFalse(model.CanEdit);

        await model.LoadCommand.ExecuteAsync(null);

        Assert.AreEqual("This device's services · 1 announced", model.LinkLabel);
        Assert.AreEqual(2, model.Rows.Count);
        Assert.AreEqual("Game server", model.Rows[0].Name);
        Assert.AreEqual("UDP 27015 · Announced to peers", model.Rows[0].Detail);
        Assert.AreEqual("TCP 631 · Not announced", model.Rows[1].Detail);
        Assert.AreEqual("Announce Game server to peers", model.Rows[0].SwitchName);
        Assert.AreEqual(
            "Printer settings page, TCP 631, Not announced",
            model.Rows[1].AccessibleName);
        Assert.IsTrue(model.CanEdit);
        Assert.IsTrue(model.HasRows);
        Assert.IsFalse(model.IsEmpty);
    }

    [TestMethod]
    public async Task An_empty_list_shows_the_empty_text()
    {
        _gateway.LocalReply = () => Task.FromResult(
            new ListLocalServicesResponse { Services = new LocalServiceList() });

        var model = await Loaded();

        Assert.IsTrue(model.IsEmpty);
        Assert.IsFalse(model.HasRows);
        Assert.AreEqual("This device's services · 0 announced", model.LinkLabel);
    }

    [TestMethod]
    public async Task A_failed_first_read_offers_try_again()
    {
        _gateway.LocalReply = () =>
            Task.FromException<ListLocalServicesResponse>(new AgentUnavailableException("", null));

        var model = await Loaded();

        Assert.IsTrue(model.IsLoadFailed);
        Assert.AreEqual("Can't reach the GrouPN service.", model.Error);
        Assert.IsFalse(model.CanEdit);

        _gateway.LocalReply = () =>
            Task.FromResult(new ListLocalServicesResponse { Services = Device.Sample() });
        await model.LoadCommand.ExecuteAsync(null);
        Assert.IsFalse(model.IsLoadFailed);
        Assert.IsFalse(model.HasError);
    }

    [TestMethod]
    public async Task A_switch_sends_the_whole_list_with_that_service_changed()
    {
        var model = await Loaded();

        await model.SetAnnouncedAsync(model.Rows[1], announced: true);

        var sent = _gateway.LocalSaves.Single();
        Assert.AreEqual(2, sent.Count);
        Assert.IsTrue(sent[0].Announced);
        Assert.IsTrue(sent[1].Announced);
        Assert.AreEqual("This device's services · 2 announced", model.LinkLabel);
        Assert.AreEqual("TCP 631 · Announced to peers", model.Rows[1].Detail);
    }

    [TestMethod]
    public async Task A_switch_set_to_its_own_value_sends_nothing()
    {
        var model = await Loaded();

        await model.SetAnnouncedAsync(model.Rows[0], announced: true);

        Assert.AreEqual(0, _gateway.LocalSaves.Count);
    }

    [TestMethod]
    public async Task A_refused_switch_goes_back_and_says_why()
    {
        _gateway.SetLocalReply = _ => Task.FromResult(new SetLocalServicesResponse
        {
            Error = Bundles.AgentError(new AgentError
            {
                AgentFailure = new AgentError.Types.AgentFailure(),
            }),
        });
        var model = await Loaded();
        var rows = model.Rows;

        await model.SetAnnouncedAsync(model.Rows[1], announced: true);

        Assert.AreEqual("The GrouPN service ran into a problem. Try again.", model.Error);
        Assert.IsFalse(model.Rows[1].Announced);
        // A new list makes the page build its rows again, so a moved switch goes back.
        Assert.AreNotSame(rows, model.Rows);
        Assert.IsTrue(model.CanEdit);
    }

    [TestMethod]
    public async Task Remove_sends_the_list_without_that_service()
    {
        var model = await Loaded();

        await model.RemoveCommand.ExecuteAsync(model.Rows[0]);

        var sent = _gateway.LocalSaves.Single();
        Assert.AreEqual("Printer settings page", sent.Single().Service.Name);
        Assert.AreEqual(1, model.Rows.Count);
        Assert.AreEqual("This device's services · 0 announced", model.LinkLabel);
    }

    [TestMethod]
    public async Task One_change_at_a_time()
    {
        var answer = new TaskCompletionSource<SetLocalServicesResponse>();
        _gateway.SetLocalReply = _ => answer.Task;
        var model = await Loaded();

        var first = model.SetAnnouncedAsync(model.Rows[1], announced: true);
        Assert.IsTrue(model.IsBusy);
        Assert.IsFalse(model.CanEdit);
        Assert.IsFalse(model.RemoveCommand.CanExecute(model.Rows[0]));
        await model.SetAnnouncedAsync(model.Rows[0], announced: false);

        answer.SetResult(new SetLocalServicesResponse { Services = Device.Sample() });
        await first;
        Assert.AreEqual(1, _gateway.LocalSaves.Count);
        Assert.IsTrue(model.CanEdit);
    }

    [TestMethod]
    public async Task A_new_service_is_announced_and_added_at_the_end()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(null);
        Assert.AreEqual("Add a service", editor.Title);
        Assert.AreEqual("Add", editor.SaveLabel);
        Assert.IsFalse(editor.CanSave);

        editor.Name = "  File share ";
        editor.Port = "445";

        Assert.IsTrue(editor.CanSave);
        Assert.IsTrue(await model.SaveEditorAsync(editor, null));
        var added = _gateway.LocalSaves.Single()[2];
        Assert.AreEqual("File share", added.Service.Name);
        Assert.AreEqual(Transport.Tcp, added.Service.Transport);
        Assert.AreEqual(445u, added.Service.Port);
        Assert.IsTrue(added.Announced);
        Assert.AreEqual(3, model.Rows.Count);
    }

    [TestMethod]
    public async Task Editing_keeps_the_announce_switch_and_the_place()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(model.Rows[1]);
        Assert.AreEqual("Edit Printer settings page", editor.Title);
        Assert.AreEqual("Save", editor.SaveLabel);
        Assert.AreEqual("631", editor.Port);
        Assert.IsTrue(editor.CanSave);

        editor.Name = "Printer";
        editor.TransportIndex = LocalServiceEditor.UdpIndex;
        Assert.IsTrue(await model.SaveEditorAsync(editor, model.Rows[1]));

        var sent = _gateway.LocalSaves.Single();
        Assert.AreEqual("Game server", sent[0].Service.Name);
        Assert.AreEqual("Printer", sent[1].Service.Name);
        Assert.AreEqual(Transport.Udp, sent[1].Service.Transport);
        Assert.IsFalse(sent[1].Announced);
    }

    [TestMethod]
    public async Task The_editor_checks_fields_as_the_agent_does()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(null);
        Assert.IsFalse(editor.HasNameError);
        Assert.IsFalse(editor.HasPortError);

        editor.Name = "   ";
        Assert.AreEqual("Enter a name.", editor.NameError);
        editor.Name = new string('x', LocalServiceEditor.MaxNameLength + 1);
        Assert.AreEqual("Use at most 64 characters.", editor.NameError);
        editor.Name = "Tab\there";
        Assert.AreEqual("The name can't hold tabs or line breaks.", editor.NameError);
        editor.Name = "Game";
        Assert.IsNull(editor.NameError);

        foreach (var port in new[] { "0", "65536", "80a", "-1" })
        {
            editor.Port = port;
            Assert.AreEqual("Enter a port from 1 to 65535.", editor.PortError, port);
            Assert.IsFalse(editor.CanSave, port);
        }

        editor.Port = "27015";
        Assert.IsNull(editor.PortError);
        editor.TransportIndex = LocalServiceEditor.UdpIndex;
        Assert.AreEqual("UDP 27015 is already on this list.", editor.PortError);
        Assert.IsFalse(editor.CanSave);
        Assert.IsFalse(await model.SaveEditorAsync(editor, null));
        Assert.AreEqual(0, _gateway.LocalSaves.Count);
    }

    [TestMethod]
    public async Task A_service_edited_in_place_does_not_clash_with_itself()
    {
        var model = await Loaded();
        var editor = model.CreateEditor(model.Rows[0]);

        editor.Name = "Game server (new)";

        Assert.IsNull(editor.PortError);
        Assert.IsTrue(editor.CanSave);
    }

    [TestMethod]
    public async Task A_refused_save_keeps_the_dialog_open_with_the_reason()
    {
        _gateway.SetLocalReply = _ => Task.FromResult(
            new SetLocalServicesResponse { Error = Invalid("port 445 is listed twice") });
        var model = await Loaded();
        var editor = model.CreateEditor(null);
        editor.Name = "File share";
        editor.Port = "445";

        Assert.IsFalse(await model.SaveEditorAsync(editor, null));

        Assert.AreEqual("The server refused this: port 445 is listed twice", editor.SaveError);
        Assert.IsFalse(editor.IsSaving);
        Assert.AreEqual(2, model.Rows.Count);
    }

    [TestMethod]
    public async Task A_full_list_turns_add_off()
    {
        var full = new LocalServiceList();
        for (uint port = 1; port <= LocalServicesViewModel.MaxServices; port++)
        {
            full.Services.Add(Device.Service($"Service {port}", Transport.Tcp, port, on: false));
        }
        _gateway.LocalReply = () =>
            Task.FromResult(new ListLocalServicesResponse { Services = full });

        var model = await Loaded();

        Assert.IsTrue(model.IsFull);
        Assert.IsFalse(model.CanAdd);
        Assert.IsTrue(model.CanEdit);
    }
}
