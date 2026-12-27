using System.IO.Pipes;
using System.Runtime.CompilerServices;
using System.Security.Principal;
using Google.Protobuf;
using Grpc.Core;
using Grpc.Net.Client;
using GrouPN.Agent.V1;
using AgentClient = GrouPN.Agent.V1.Agent.AgentClient;

namespace GrouPN.ViewModels.Agent;

/// <summary>
/// The agent over its named pipe, with the M0.3 channel: every HTTP/2 connection is a pipe
/// opened by <see cref="SocketsHttpHandler.ConnectCallback"/>.
/// </summary>
public sealed class PipeAgentGateway : IAgentGateway, IDisposable
{
    // A missing pipe is waited for this long before the call fails as unavailable.
    private static readonly TimeSpan ConnectTimeout = TimeSpan.FromSeconds(2);
    private static readonly TimeSpan CallTimeout = TimeSpan.FromSeconds(30);
    // The agent answers an address change after the server (10 s), the tunnel restart and up to
    // 30 s of confirmation from the new address, so the usual limit would cut a slow one short.
    private static readonly TimeSpan AddressChangeTimeout = TimeSpan.FromSeconds(60);

    private readonly GrpcChannel _channel;
    private readonly AgentClient _client;

    public PipeAgentGateway(string pipeName)
    {
        var handler = new SocketsHttpHandler
        {
            ConnectCallback = (_, cancellationToken) => OpenPipeAsync(pipeName, cancellationToken),
        };
        // The authority is never resolved: every connection comes from ConnectCallback.
        _channel = GrpcChannel.ForAddress(
            "http://localhost",
            new GrpcChannelOptions { HttpHandler = handler });
        _client = new AgentClient(_channel);
    }

    public void Dispose() => _channel.Dispose();

    public async IAsyncEnumerable<AgentStatus> WatchStatusAsync(
        [EnumeratorCancellation] CancellationToken cancellationToken)
    {
        using var call = _client.WatchStatus(
            new WatchStatusRequest(),
            cancellationToken: cancellationToken);
        while (true)
        {
            bool more;
            try
            {
                more = await call.ResponseStream.MoveNext(cancellationToken);
            }
            catch (RpcException error) when (!cancellationToken.IsCancellationRequested)
            {
                throw Translate(error);
            }
            if (!more)
            {
                yield break;
            }
            yield return call.ResponseStream.Current.Status;
        }
    }

    public Task<ConnectResponse> ConnectAsync(CancellationToken cancellationToken) =>
        Invoke(options => _client.ConnectAsync(new ConnectRequest(), options), cancellationToken);

    public Task<DisconnectResponse> DisconnectAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.DisconnectAsync(new DisconnectRequest(), options),
            cancellationToken);

    public Task<SetProfileResponse> SetProfileAsync(
        Profile profile,
        CancellationToken cancellationToken)
    {
        var request = new SetProfileRequest { Profile = profile };
        return Invoke(options => _client.SetProfileAsync(request, options), cancellationToken);
    }

    public Task<SetExitResponse> SetExitAsync(Exit exit, CancellationToken cancellationToken)
    {
        var request = new SetExitRequest { Exit = exit };
        return Invoke(options => _client.SetExitAsync(request, options), cancellationToken);
    }

    public Task<ListPeersResponse> ListPeersAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListPeersAsync(new ListPeersRequest(), options),
            cancellationToken);

    public Task<ListDevicesResponse> ListDevicesAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListDevicesAsync(new ListDevicesRequest(), options),
            cancellationToken);

    public Task<ListPeerNamesResponse> ListPeerNamesAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListPeerNamesAsync(new ListPeerNamesRequest(), options),
            cancellationToken);

    public Task<ListServicesResponse> ListServicesAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListServicesAsync(new ListServicesRequest(), options),
            cancellationToken);

    public Task<ListFreeAddressesResponse> ListFreeAddressesAsync(
        CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListFreeAddressesAsync(new ListFreeAddressesRequest(), options),
            cancellationToken);

    public Task<RequestAddressResponse> RequestAddressAsync(
        uint host,
        CancellationToken cancellationToken)
    {
        var request = new RequestAddressRequest { Host = host };
        return Invoke(
            options => _client.RequestAddressAsync(request, options),
            cancellationToken,
            AddressChangeTimeout);
    }

    public Task<ListLocalServicesResponse> ListLocalServicesAsync(
        CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListLocalServicesAsync(new ListLocalServicesRequest(), options),
            cancellationToken);

    public Task<SetLocalServicesResponse> SetLocalServicesAsync(
        IEnumerable<LocalService> services,
        CancellationToken cancellationToken)
    {
        var request = new SetLocalServicesRequest();
        request.Services.Add(services);
        return Invoke(
            options => _client.SetLocalServicesAsync(request, options),
            cancellationToken);
    }

    public Task<SetServiceLevelResponse> SetServiceLevelAsync(
        string peer,
        Transport transport,
        uint port,
        AccessLevel? level,
        string? profile,
        CancellationToken cancellationToken)
    {
        var request = new SetServiceLevelRequest { Peer = peer, Transport = transport, Port = port };
        if (level is { } set)
        {
            request.Level = set;
        }
        if (profile is not null)
        {
            request.Profile = profile;
        }
        return Invoke(
            options => _client.SetServiceLevelAsync(request, options),
            cancellationToken);
    }

    public Task<SetAdapterRuleResponse> SetAdapterRuleAsync(
        string id,
        AdapterRule rule,
        CancellationToken cancellationToken)
    {
        var request = new SetAdapterRuleRequest { Id = id, Rule = rule };
        return Invoke(options => _client.SetAdapterRuleAsync(request, options), cancellationToken);
    }

    public Task<ClearAdapterRuleResponse> ClearAdapterRuleAsync(
        string id,
        CancellationToken cancellationToken)
    {
        var request = new ClearAdapterRuleRequest { Id = id };
        return Invoke(
            options => _client.ClearAdapterRuleAsync(request, options),
            cancellationToken);
    }

    public Task<ListAdapterExceptionsResponse> ListAppAdaptersAsync(
        CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListAdapterExceptionsAsync(
                new ListAdapterExceptionsRequest(),
                options),
            cancellationToken);

    public Task<SetAdapterExceptionResponse> SetAppAdaptersAsync(
        AdapterException wanted,
        CancellationToken cancellationToken)
    {
        var request = new SetAdapterExceptionRequest { Exception = wanted };
        return Invoke(
            options => _client.SetAdapterExceptionAsync(request, options),
            cancellationToken);
    }

    public Task<ClearAdapterExceptionResponse> ClearAppAdaptersAsync(
        string app,
        CancellationToken cancellationToken)
    {
        var request = new ClearAdapterExceptionRequest { App = app };
        return Invoke(
            options => _client.ClearAdapterExceptionAsync(request, options),
            cancellationToken);
    }

    public Task<ListRulesResponse> ListRulesAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ListRulesAsync(new ListRulesRequest(), options),
            cancellationToken);

    public Task<AddRuleResponse> AddRuleAsync(
        RuleList list,
        string value,
        DomainMatch match,
        string? profile,
        CancellationToken cancellationToken)
    {
        var request = new AddRuleRequest { List = list, Value = value, DomainMatch = match };
        if (profile is not null)
        {
            request.Profile = profile;
        }
        return Invoke(options => _client.AddRuleAsync(request, options), cancellationToken);
    }

    public Task<UpdateRuleResponse> UpdateRuleAsync(
        RoutingRule rule,
        RuleList list,
        string value,
        DomainMatch match,
        string? profile,
        CancellationToken cancellationToken)
    {
        var request = new UpdateRuleRequest
        {
            Rule = rule,
            List = list,
            Value = value,
            DomainMatch = match,
        };
        if (profile is not null)
        {
            request.Profile = profile;
        }
        return Invoke(options => _client.UpdateRuleAsync(request, options), cancellationToken);
    }

    public Task<RemoveRuleResponse> RemoveRuleAsync(
        RoutingRule rule,
        CancellationToken cancellationToken)
    {
        var request = new RemoveRuleRequest { Rule = rule };
        return Invoke(options => _client.RemoveRuleAsync(request, options), cancellationToken);
    }

    public Task<ImportRulesResponse> ImportRulesAsync(
        ReadOnlyMemory<byte> content,
        bool dryRun,
        CancellationToken cancellationToken)
    {
        var request = new ImportRulesRequest
        {
            Content = ByteString.CopyFrom(content.Span),
            DryRun = dryRun,
        };
        return Invoke(options => _client.ImportRulesAsync(request, options), cancellationToken);
    }

    public Task<ExportRulesResponse> ExportRulesAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.ExportRulesAsync(new ExportRulesRequest(), options),
            cancellationToken);

    public Task<PreviewBundleResponse> PreviewBundleAsync(
        ReadOnlyMemory<byte> bundle,
        CancellationToken cancellationToken)
    {
        var request = new PreviewBundleRequest { Bundle = ByteString.CopyFrom(bundle.Span) };
        return Invoke(options => _client.PreviewBundleAsync(request, options), cancellationToken);
    }

    public Task<ImportBundleResponse> ImportBundleAsync(
        ReadOnlyMemory<byte> bundle,
        Profile startProfile,
        bool connect,
        string? name,
        CancellationToken cancellationToken)
    {
        var request = new ImportBundleRequest
        {
            Bundle = ByteString.CopyFrom(bundle.Span),
            StartProfile = startProfile,
            Connect = connect,
        };
        if (name is not null)
        {
            request.Name = name;
        }
        return Invoke(options => _client.ImportBundleAsync(request, options), cancellationToken);
    }

    public Task<ConnectProfileResponse> ConnectProfileAsync(
        string profile,
        CancellationToken cancellationToken)
    {
        var request = new ConnectProfileRequest { Profile = profile };
        return Invoke(options => _client.ConnectProfileAsync(request, options), cancellationToken);
    }

    public Task<DisconnectProfileResponse> DisconnectProfileAsync(
        string profile,
        CancellationToken cancellationToken)
    {
        var request = new DisconnectProfileRequest { Profile = profile };
        return Invoke(
            options => _client.DisconnectProfileAsync(request, options),
            cancellationToken);
    }

    public Task<SelectProfileResponse> SelectProfileAsync(
        string profile,
        CancellationToken cancellationToken)
    {
        var request = new SelectProfileRequest { Profile = profile };
        return Invoke(options => _client.SelectProfileAsync(request, options), cancellationToken);
    }

    public Task<RenameProfileResponse> RenameProfileAsync(
        string profile,
        string name,
        CancellationToken cancellationToken)
    {
        var request = new RenameProfileRequest { Profile = profile, Name = name };
        return Invoke(options => _client.RenameProfileAsync(request, options), cancellationToken);
    }

    public Task<RemoveProfileResponse> RemoveProfileAsync(
        string profile,
        CancellationToken cancellationToken)
    {
        var request = new RemoveProfileRequest { Profile = profile };
        return Invoke(options => _client.RemoveProfileAsync(request, options), cancellationToken);
    }

    public Task<CreateAdminChallengeResponse> CreateAdminChallengeAsync(
        AdminAction action,
        CancellationToken cancellationToken)
    {
        var request = new CreateAdminChallengeRequest { Action = action };
        return Invoke(
            options => _client.CreateAdminChallengeAsync(request, options),
            cancellationToken);
    }

    public Task<RunAdminActionResponse> RunAdminActionAsync(
        string nonce,
        string signature,
        CancellationToken cancellationToken)
    {
        var request = new RunAdminActionRequest { Nonce = nonce, Signature = signature };
        return Invoke(options => _client.RunAdminActionAsync(request, options), cancellationToken);
    }

    public Task<GetAuditLogResponse> GetAuditLogAsync(
        uint limit,
        CancellationToken cancellationToken)
    {
        var request = new GetAuditLogRequest { Limit = limit };
        return Invoke(options => _client.GetAuditLogAsync(request, options), cancellationToken);
    }

    public Task<GetServerSettingsResponse> GetServerSettingsAsync(
        CancellationToken cancellationToken) =>
        Invoke(
            options => _client.GetServerSettingsAsync(new GetServerSettingsRequest(), options),
            cancellationToken);

    public Task<ExportDiagnosticsResponse> ExportDiagnosticsAsync(
        string client,
        CancellationToken cancellationToken)
    {
        var request = new ExportDiagnosticsRequest { Client = client };
        return Invoke(
            options => _client.ExportDiagnosticsAsync(request, options),
            cancellationToken);
    }

    public Task<GetAgentInfoResponse> GetAgentInfoAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.GetAgentInfoAsync(new GetAgentInfoRequest(), options),
            cancellationToken);

    public Task<GetUpdatesResponse> GetUpdatesAsync(CancellationToken cancellationToken) =>
        Invoke(
            options => _client.GetUpdatesAsync(new GetUpdatesRequest(), options),
            cancellationToken);

    public Task<SetAutoUpdateResponse> SetAutoUpdateAsync(
        bool enabled,
        CancellationToken cancellationToken)
    {
        var request = new SetAutoUpdateRequest { Enabled = enabled };
        return Invoke(options => _client.SetAutoUpdateAsync(request, options), cancellationToken);
    }

    public Task<SetLanDirectResponse> SetLanDirectAsync(
        bool enabled,
        CancellationToken cancellationToken)
    {
        var request = new SetLanDirectRequest { Enabled = enabled };
        return Invoke(options => _client.SetLanDirectAsync(request, options), cancellationToken);
    }

    public Task<CheckForUpdatesResponse> CheckForUpdatesAsync(
        CancellationToken cancellationToken) =>
        Invoke(
            options => _client.CheckForUpdatesAsync(new CheckForUpdatesRequest(), options),
            cancellationToken);

    private static async ValueTask<Stream> OpenPipeAsync(
        string pipeName,
        CancellationToken cancellationToken)
    {
        // Identification lets the agent read this process's token without acting as it.
        var pipe = new NamedPipeClientStream(
            ".",
            pipeName,
            PipeDirection.InOut,
            PipeOptions.Asynchronous,
            TokenImpersonationLevel.Identification);
        try
        {
            await pipe.ConnectAsync(ConnectTimeout, cancellationToken);
            return pipe;
        }
        catch
        {
            await pipe.DisposeAsync();
            throw;
        }
    }

    private static async Task<T> Invoke<T>(
        Func<CallOptions, AsyncUnaryCall<T>> call,
        CancellationToken cancellationToken,
        TimeSpan? timeout = null)
    {
        var options = new CallOptions(
            deadline: DateTime.UtcNow + (timeout ?? CallTimeout),
            cancellationToken: cancellationToken);
        try
        {
            return await call(options).ResponseAsync;
        }
        catch (RpcException error) when (!cancellationToken.IsCancellationRequested)
        {
            throw Translate(error);
        }
    }

    private static AgentException Translate(RpcException error) =>
        error.StatusCode switch
        {
            StatusCode.Unavailable or StatusCode.DeadlineExceeded or StatusCode.Cancelled =>
                new AgentUnavailableException(error.Status.Detail, error),
            StatusCode.Unimplemented => new AgentOutdatedException(error.Status.Detail, error),
            _ => new AgentFaultException(error.Status.Detail, error),
        };
}
