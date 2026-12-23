using GrouPN.Agent.V1;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class HubsViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeClipboard _clipboard = new();
    private readonly List<string> _announced = [];
    private readonly List<string?> _finished = [];

    private HubsViewModel Model(AgentStatus status)
    {
        var model = new HubsViewModel(_gateway, _clipboard);
        model.Announced += (_, sentence) => _announced.Add(sentence);
        model.Finished += (_, refusal) => _finished.Add(refusal);
        model.Apply(status);
        return model;
    }

    private static HubRow Row(HubsViewModel model, string name) =>
        model.Rows.Single(row => row.Name == name);

    [TestMethod]
    public void Each_hub_is_a_row_with_the_designs_state_and_button()
    {
        var model = Model(SampleHubs.Three());

        CollectionAssert.AreEqual(
            new[] { "home", "office", "lab" },
            model.Rows.Select(row => row.Name).ToList());
        CollectionAssert.AreEqual(
            new[] { "Connected · selected", "Connected · LAN only", "Off" },
            model.Rows.Select(row => row.StateLine).ToList());
        CollectionAssert.AreEqual(
            new[] { HubAction.None, HubAction.Disconnect, HubAction.Connect },
            model.Rows.Select(row => row.Action).ToList());
        Assert.AreEqual("2 of 3 connected", model.Summary);
        Assert.AreEqual("Disconnect office", Row(model, "office").ActionName);
        Assert.AreEqual("10.67.0.21", Row(model, "office").Address);
        Assert.AreEqual("Remove home (select another hub first)", Row(model, "home").RemoveLabel);
        Assert.IsTrue(model.Rows.All(row => !row.HasNote));
        Assert.IsTrue(model.CanAdd);
        Assert.IsFalse(model.HasLimitNote);
    }

    [TestMethod]
    public void Rows_keep_their_place_and_identity_when_another_hub_is_selected()
    {
        var model = Model(SampleHubs.Three());
        var before = model.Rows.ToList();

        model.Apply(SampleHubs.Selecting(SampleHubs.Three(), SampleHubs.Office));

        CollectionAssert.AreEqual(before, model.Rows.ToList());
        Assert.IsTrue(Row(model, "office").IsSelected);
        Assert.AreEqual("Connected · LAN only", Row(model, "home").StateLine);
    }

    [TestMethod]
    public void A_removed_hubs_row_goes_and_an_added_one_takes_its_slot()
    {
        var model = Model(SampleHubs.Three());
        var home = Row(model, "home");
        var lab = Row(model, "lab");
        var status = SampleHubs.Three();
        status.Profiles.RemoveAt(1);

        model.Apply(status);
        CollectionAssert.AreEqual(new[] { home, lab }, model.Rows.ToList());

        model.Apply(SampleHubs.Three());
        CollectionAssert.AreEqual(
            new[] { "home", "office", "lab" },
            model.Rows.Select(row => row.Name).ToList());
        Assert.AreSame(lab, model.Rows[2]);
    }

    [TestMethod]
    [DataRow(1, "GrouPN keeps trying. 1 rule that uses office is skipped until it answers.")]
    [DataRow(3, "GrouPN keeps trying. 3 rules that use office are skipped until it answers.")]
    public void A_hub_that_cant_be_reached_says_what_is_skipped(int rules, string note)
    {
        var model = Model(SampleHubs.Three(office: SampleHubs.Lost()));
        model.SetRuleUses(new Dictionary<string, int> { [SampleHubs.Office] = rules });

        var office = Row(model, "office");
        Assert.AreEqual("Can't be reached", office.StateLine);
        Assert.IsTrue(office.IsUnreachable);
        Assert.AreEqual(note, office.Note);
        Assert.IsFalse(office.IsNoteError);
        Assert.AreEqual(HubAction.Disconnect, office.Action);
        Assert.AreEqual("1 of 3 connected · 1 can't be reached", model.Summary);
    }

    [TestMethod]
    public void An_off_hub_says_which_rules_still_use_it()
    {
        var model = Model(SampleHubs.Three());

        model.SetRuleUses(new Dictionary<string, int> { [SampleHubs.Lab] = 1 });
        Assert.AreEqual("Off · 1 rule still uses it", Row(model, "lab").StateLine);

        model.SetRuleUses(new Dictionary<string, int> { [SampleHubs.Lab] = 2 });
        Assert.AreEqual("Off · 2 rules still use it", Row(model, "lab").StateLine);
    }

    [TestMethod]
    public void An_off_hub_whose_exit_is_down_is_off_and_keeps_trying()
    {
        var status = SampleHubs.Three();
        SampleHubs.Of(status, SampleHubs.Lab).ExitUp = false;
        var model = Model(status);
        Assert.IsFalse(Row(model, "lab").HasNote, "no rule uses it, so nothing is tried");

        model.SetRuleUses(new Dictionary<string, int> { [SampleHubs.Lab] = 1 });

        var lab = Row(model, "lab");
        Assert.AreEqual("Off", lab.StateLine);
        Assert.IsFalse(lab.IsUnreachable);
        Assert.AreEqual(
            "GrouPN keeps trying. 1 rule that uses lab is skipped until it answers.",
            lab.Note);
    }

    [TestMethod]
    public async Task A_rows_button_sends_one_change_at_a_time_by_id()
    {
        var model = Model(SampleHubs.Three());
        var answer = new TaskCompletionSource<Error?>();
        _gateway.HubReply = () => answer.Task;

        var change = model.ActCommand.ExecuteAsync(Row(model, "office"));

        Assert.IsFalse(model.CanAct);
        await model.SelectAsync(SampleHubs.Lab);
        CollectionAssert.AreEqual(new[] { "disconnect id-office" }, _gateway.HubChanges);

        answer.SetResult(null);
        await change;
        Assert.IsTrue(model.CanAct);
        CollectionAssert.AreEqual(new string?[] { null }, _finished);

        _gateway.HubReply = () => Task.FromResult<Error?>(null);
        await model.ActCommand.ExecuteAsync(Row(model, "home"));
        await model.SelectAsync(SampleHubs.Office);
        CollectionAssert.AreEqual(
            new[] { "disconnect id-office", "select id-office" },
            _gateway.HubChanges);
    }

    [TestMethod]
    public async Task Selecting_the_selected_hub_sends_nothing_and_shows_the_selection_again()
    {
        var model = Model(SampleHubs.Three());
        var raised = 0;
        Row(model, "home").PropertyChanged += (_, args) =>
            raised += args.PropertyName == nameof(HubRow.IsSelected) ? 1 : 0;

        await model.SelectAsync(SampleHubs.Home);

        Assert.AreEqual(0, _gateway.HubChanges.Count);
        Assert.AreEqual(1, raised);
    }

    [TestMethod]
    public async Task A_refused_overlap_names_the_hub_in_the_way_until_it_is_off()
    {
        var model = Model(SampleHubs.Three());
        _gateway.HubReply = () => Task.FromResult<Error?>(SampleHubs.Conflict("agent's words"));

        await model.SetConnectedAsync(SampleHubs.Lab, connected: true);

        const string Overlap =
            "lab and home both use 10.66.0.0/24. Disconnect home first, then connect lab.";
        var lab = Row(model, "lab");
        Assert.AreEqual(Overlap, lab.Note);
        Assert.IsTrue(lab.IsNoteError);
        CollectionAssert.AreEqual(new[] { Overlap }, _finished);

        model.Apply(SampleHubs.On(Statuses.Off()));
        Assert.IsFalse(Row(model, "lab").HasNote);
    }

    [TestMethod]
    public void A_hub_the_agent_keeps_off_says_why()
    {
        var status = SampleHubs.Three();
        SampleHubs.Of(status, SampleHubs.Lab).Refused = "the agent's reason";

        Assert.AreEqual(
            "lab and home both use 10.66.0.0/24. Disconnect home first, then connect lab.",
            Row(Model(status), "lab").Note);

        SampleHubs.Of(status, SampleHubs.Lab).Overlay = "10.68.0.0/24";
        Assert.AreEqual("the agent's reason", Row(Model(status), "lab").Note);
    }

    [TestMethod]
    public void Only_a_change_of_another_hub_is_announced()
    {
        var model = Model(SampleHubs.Three());
        Assert.AreEqual(0, _announced.Count);

        model.Apply(SampleHubs.Three(office: SampleHubs.Lost(), lab: SampleHubs.Starting()));
        CollectionAssert.AreEqual(
            new[] { "office can't be reached", "lab is connecting" },
            _announced);

        // After the agent was away, its first status is news to nobody.
        model.SetUnreachable();
        model.Apply(SampleHubs.Three());
        Assert.AreEqual(2, _announced.Count);
    }

    [TestMethod]
    public void A_full_device_says_so_and_adds_no_hub()
    {
        var status = SampleHubs.Three();
        status.MaxProfiles = 3;

        var model = Model(status);

        Assert.IsFalse(model.CanAdd);
        Assert.AreEqual(
            "This device holds 3 hubs at most. Remove one to add another.",
            model.LimitNote);
    }

    [TestMethod]
    public void Nothing_can_be_done_while_the_agent_is_away()
    {
        var model = Model(SampleHubs.Three());

        model.SetServiceReconnecting();

        Assert.AreEqual(3, model.Rows.Count);
        Assert.IsFalse(model.CanAct);
        Assert.IsFalse(model.CanAdd);
        Assert.IsNull(model.CreateRename(Row(model, "office")));
        Assert.IsNull(model.CreateRemoval(Row(model, "office")));
    }

    [TestMethod]
    [DataRow("", "Enter a name.")]
    [DataRow("my office", "A name can't contain spaces. Try my-office.")]
    [DataRow("my_office", "Use only letters, digits and hyphens. Try my-office.")]
    [DataRow("-shop", "A name can't start or end with a hyphen. Try shop.")]
    [DataRow("---", "A name can't start or end with a hyphen.")]
    public void A_name_is_checked_as_it_is_typed(string typed, string problem)
    {
        var model = Model(SampleHubs.Three());
        var rename = model.CreateRename(Row(model, "office"))!;
        Assert.AreEqual("Rename office", rename.Title);
        Assert.IsFalse(rename.CanSave, "nothing changed yet");

        rename.Input = typed;

        Assert.AreEqual(problem, rename.Error);
        Assert.IsFalse(rename.CanSave);
    }

    [TestMethod]
    public async Task A_rename_goes_by_id_and_a_refusal_stays_in_the_dialog()
    {
        var model = Model(SampleHubs.Three());
        var rename = model.CreateRename(Row(model, "office"))!;
        rename.Input = " shop ";
        _gateway.HubReply = () => Task.FromResult<Error?>(SampleHubs.Conflict("Not now."));

        Assert.IsFalse(await model.SaveRenameAsync(rename));
        Assert.AreEqual("Not now.", rename.Error);
        Assert.IsFalse(Row(model, "office").HasNote);

        rename.Input = "shop";
        Assert.IsFalse(rename.HasError);
        _gateway.HubReply = () => Task.FromResult<Error?>(null);
        Assert.IsTrue(await model.SaveRenameAsync(rename));
        CollectionAssert.AreEqual(
            new[] { "rename id-office to shop", "rename id-office to shop" },
            _gateway.HubChanges);
    }

    [TestMethod]
    public async Task Removing_asks_first_and_says_what_its_rules_do_after()
    {
        var model = Model(SampleHubs.Three());
        Assert.IsNull(model.CreateRemoval(Row(model, "home")), "the selected hub stays");
        Assert.IsNull(model.CreateRemoval(Row(model, "office"))!.RulesNote);
        model.SetRuleUses(new Dictionary<string, int> { [SampleHubs.Office] = 2 });

        var removal = model.CreateRemoval(Row(model, "office"))!;

        Assert.AreEqual("Remove office from this device?", removal.Title);
        Assert.AreEqual(
            "2 rules use office. They stay in the list but do nothing until you add office again.",
            removal.RulesNote);
        Assert.AreEqual(0, _gateway.HubChanges.Count);
        await model.RemoveAsync(removal);
        CollectionAssert.AreEqual(new[] { "remove id-office" }, _gateway.HubChanges);
    }

    [TestMethod]
    public void A_dialog_closes_when_its_hub_goes()
    {
        var model = Model(SampleHubs.Three());
        var closed = 0;
        model.DialogsClosed += (_, _) => closed++;
        model.CreateRemoval(Row(model, "office"));
        var status = SampleHubs.Three();
        status.Profiles.RemoveAt(2);

        model.Apply(status);
        Assert.AreEqual(0, closed, "another hub went");
        status.Profiles.RemoveAt(1);
        model.Apply(status);
        Assert.AreEqual(1, closed);
    }

    [TestMethod]
    public void Copy_takes_this_devices_address_on_that_hub()
    {
        var model = Model(SampleHubs.Three());

        model.CopyAddressCommand.Execute(Row(model, "office"));

        Assert.AreEqual("10.67.0.21", _clipboard.Text);
    }
}
