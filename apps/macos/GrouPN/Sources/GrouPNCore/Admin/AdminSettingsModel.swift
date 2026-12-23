import AgentContract
import Observation

/// Admin's Server settings: the site REALITY borrows and the CDN fallback, read from the server
/// as they are now. Each change is signed and audited, and changes every device's transport, so
/// its sheet says what it does first. Turning the CDN fallback on or off leaves a root step on
/// the server, which the page shows with Copy Command until it is dismissed.
@MainActor
@Observable
public final class AdminSettingsModel {
    @ObservationIgnored private let session: AdminSession
    @ObservationIgnored private let clipboard: any Clipboard

    /// The settings as last read; nil before a read worked.
    public private(set) var settings: ServerSettings?
    public private(set) var isLoading = false
    public private(set) var isBusy = false
    public private(set) var error: String?
    /// What the last change did, such as "Changed the SNI to www.example.org".
    public private(set) var notice: String?
    /// The root command the server needs next; nil when none is waiting.
    public private(set) var rootStep: String?

    public init(session: AdminSession, clipboard: any Clipboard) {
        self.session = session
        self.clipboard = clipboard
    }

    public var isLoaded: Bool {
        settings != nil
    }

    /// A first read failed: the page shows why with Try Again in place of the values.
    public var isLoadFailed: Bool {
        !isLoaded && !isLoading && error != nil
    }

    public var sni: String {
        settings?.realitySni ?? ""
    }

    public var isCdnOn: Bool {
        settings?.hasCdn == true
    }

    /// "Turn On…" while off, "Change…" while on.
    public var cdnSetLabel: String {
        isCdnOn ? Strings.adminCdnChange : Strings.adminCdnTurnOn
    }

    /// "cdn.example.com", or "Off".
    public var cdnSummary: String {
        guard let settings, settings.hasCdn else { return Strings.adminCdnOff }
        return settings.cdn.domain
    }

    /// "Port 2053 · edge 198.51.100.7"; empty while off.
    public var cdnDetail: String {
        guard let settings, settings.hasCdn else { return "" }
        let cdn = settings.cdn
        let port = Strings.adminCdnPort(String(cdn.originPort))
        return cdn.hasEdge
            ? [port, Strings.adminCdnEdge(cdn.edge)].joined(separator: Strings.lineSeparator)
            : port
    }

    /// What an SNI change does to devices, by whether the CDN can carry them.
    public var sniImpact: String {
        isCdnOn ? Strings.adminSniImpactCdn : Strings.adminSniImpactNoCdn
    }

    public var canChange: Bool {
        isLoaded && !isLoading && !isBusy
    }

    /// Forgets what was read from the hub before.
    func forget() {
        settings = nil
        error = nil
        notice = nil
        rootStep = nil
    }

    /// Reads the settings from the server.
    public func load() async {
        guard !isLoading else { return }
        isLoading = true
        defer { isLoading = false }
        let (settings, error) = await session.readServerSettings()
        self.error = error
        if let settings {
            self.settings = settings
        }
    }

    public func newSniForm() -> SniForm {
        SniForm(current: sni)
    }

    public func newCdnForm() -> CdnForm {
        CdnForm(current: isCdnOn ? settings?.cdn : nil)
    }

    /// Changes the SNI; false with the reason on the form.
    public func changeSni(_ form: SniForm) async -> Bool {
        guard let sni = form.sni else { return false }
        return await change(
            .with { $0.setRealitySni.sni = sni },
            notice: Strings.adminSniChanged(sni),
            showError: { form.error = $0 },
            showBusy: { form.isBusy = $0 }
        )
    }

    /// Turns the CDN fallback on or changes it; false with the reason on the form.
    public func setCdn(_ form: CdnForm) async -> Bool {
        guard let cdn = form.toSettings() else { return false }
        return await change(
            .with { $0.setCdn.cdn = cdn },
            notice: form.isNew
                ? Strings.adminCdnTurnedOn(cdn.domain)
                : Strings.adminCdnChanged(cdn.domain),
            showError: { form.error = $0 },
            showBusy: { form.isBusy = $0 }
        )
    }

    /// Turns the CDN fallback off, once the user confirmed it.
    @discardableResult
    public func turnOffCdn() async -> Bool {
        await change(
            .with { $0.setCdn = AdminAction.SetCdn() },
            notice: Strings.adminCdnTurnedOff,
            showError: { self.error = $0 },
            showBusy: { _ in }
        )
    }

    public func copyRootStep() {
        if let rootStep {
            clipboard.setText(rootStep)
        }
    }

    public func dismissRootStep() {
        rootStep = nil
    }

    private func change(
        _ action: AdminAction,
        notice: String,
        showError: (String?) -> Void,
        showBusy: (Bool) -> Void
    ) async -> Bool {
        guard canChange else { return false }
        isBusy = true
        showBusy(true)
        showError(nil)
        self.notice = nil
        let result = await session.run(action)
        showBusy(false)
        isBusy = false
        guard let outcome = result.outcome else {
            showError(result.error)
            return false
        }
        self.notice = notice
        if case .settingsChanged(let changed)? = outcome.outcome, changed.hasRootStep {
            rootStep = changed.rootStep
        }
        await load()
        return true
    }
}
