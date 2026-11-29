using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class FirstRunViewModelTests
{
    private static readonly PickedFile NodeFile = new("laptop-07.groupn", [1, 2, 3]);

    private readonly FakeGateway _gateway = new();

    private FirstRunViewModel Model(PickedFile? picked = null) =>
        new(_gateway, new Picker(picked));

    [TestMethod]
    public async Task A_node_bundle_is_reviewed_then_imported_and_connected()
    {
        var model = Model(NodeFile);
        var imported = 0;
        model.Imported += (_, _) => imported++;
        Assert.IsFalse(model.ImportAndConnectCommand.CanExecute(null));

        await model.ChooseFileCommand.ExecuteAsync(null);

        Assert.AreEqual(FirstRunStep.Review, model.Step);
        Assert.AreEqual("laptop-07.groupn", model.FileName);
        Assert.AreEqual("laptop-07", model.Device);
        Assert.AreEqual("Node, this computer", model.Kind);
        Assert.AreEqual("10.66.0.21", model.Address);
        Assert.AreEqual(2, model.StartProfileIndex);
        Assert.IsTrue(model.ImportAndConnectCommand.CanExecute(null));

        await model.ImportAndConnectCommand.ExecuteAsync(null);

        Assert.AreEqual((Profile.Full, true), _gateway.LastImport);
        Assert.AreEqual(1, imported);
    }

    [TestMethod]
    public async Task Import_only_sends_the_chosen_start_profile()
    {
        var model = Model();
        await model.LoadAsync(NodeFile);
        model.StartProfileIndex = 0;

        await model.ImportOnlyCommand.ExecuteAsync(null);

        Assert.AreEqual((Profile.Lan, false), _gateway.LastImport);
    }

    [TestMethod]
    public async Task A_phone_bundle_is_refused_at_the_file_with_its_name()
    {
        _gateway.PreviewReply = _ => new PreviewBundleResponse
        {
            Error = Bundles.AgentError(new AgentError
            {
                BundleForPhone = new AgentError.Types.BundleForPhone { Name = "phone-03" },
            }),
        };
        var model = Model();

        await model.LoadAsync(new PickedFile("phone-03.groupn", [1]));

        Assert.AreEqual(FirstRunStep.FileError, model.Step);
        Assert.AreEqual("phone-03.groupn", model.FileName);
        Assert.AreEqual(
            "This bundle is for a phone. Import it in the sing-box app on phone-03, and choose "
                + "the bundle made for this computer here.",
            model.FileError);
        Assert.IsFalse(model.ImportAndConnectCommand.CanExecute(null));
    }

    [TestMethod]
    public async Task Files_that_cannot_be_bundles_never_reach_the_agent()
    {
        var model = Model();
        var notABundle =
            "This file isn't a GrouPN bundle. Choose the .groupn file your admin sent.";

        await model.LoadAsync(new PickedFile("empty.groupn", []));
        Assert.AreEqual(notABundle, model.FileError);

        var large = new byte[FirstRunViewModel.MaxBundleBytes + 1];
        await model.LoadAsync(new PickedFile("large.groupn", large));
        Assert.AreEqual(notABundle, model.FileError);

        await model.LoadAsync(new PickedFile("locked.groupn", null));
        Assert.AreEqual(
            "This file can't be read. Choose another copy of the bundle.",
            model.FileError);

        Assert.AreEqual(0, _gateway.Previews);
    }

    [TestMethod]
    public async Task A_missing_agent_says_the_service_is_not_running()
    {
        _gateway.PreviewReply = _ => throw new AgentUnavailableException("gone", null);
        var model = Model();

        await model.LoadAsync(NodeFile);

        Assert.AreEqual(FirstRunStep.FileError, model.Step);
        Assert.AreEqual(
            "The GrouPN service isn't running on this device, so the bundle can't be imported. "
                + "Start the service, then try again.",
            model.FileError);
    }

    [TestMethod]
    public async Task A_busy_agent_keeps_the_review_open()
    {
        _gateway.ImportReply = () => new ImportBundleResponse
        {
            Error = Bundles.AgentError(new AgentError { Busy = new AgentError.Types.Busy() }),
        };
        var model = Model();
        await model.LoadAsync(NodeFile);

        await model.ImportAndConnectCommand.ExecuteAsync(null);

        Assert.AreEqual(FirstRunStep.Review, model.Step);
        Assert.AreEqual(
            "GrouPN is busy with another change. Try again in a moment.",
            model.ImportError);
        Assert.IsTrue(model.HasImportError);
        Assert.IsTrue(model.ImportAndConnectCommand.CanExecute(null));

        _gateway.ImportReply = () => new ImportBundleResponse { Summary = Bundles.Node() };
        await model.ImportAndConnectCommand.ExecuteAsync(null);
        Assert.IsFalse(model.HasImportError);
    }

    [TestMethod]
    public async Task Reset_returns_to_the_empty_page()
    {
        var model = Model();
        await model.LoadAsync(NodeFile);
        model.StartProfileIndex = 0;

        model.Reset();

        Assert.AreEqual(FirstRunStep.Choose, model.Step);
        Assert.AreEqual(2, model.StartProfileIndex);
        Assert.IsFalse(model.ImportOnlyCommand.CanExecute(null));
    }

    private sealed class Picker(PickedFile? picked) : IBundlePicker
    {
        public Task<PickedFile?> PickAsync() => Task.FromResult(picked);
    }
}
