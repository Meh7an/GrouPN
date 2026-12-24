package tech.mehran.groupn.update

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.ParcelFileDescriptor
import android.util.Log
import java.io.File
import java.net.InetAddress
import tech.mehran.groupn.vpn.PhysicalNetworks
import uniffi.mobile_core.DownloadWatch
import uniffi.mobile_core.DownloadedRelease
import uniffi.mobile_core.NewestRelease
import uniffi.mobile_core.UpdateException
import uniffi.mobile_core.UpdateNetwork
import uniffi.mobile_core.downloadRelease
import uniffi.mobile_core.newestRelease

/** The network under the VPN, which the VPN's own traffic leaves by, while [use] looks at it. */
class UnderlyingNetwork private constructor(private val networks: PhysicalNetworks) {
    val network: Network? get() = networks.current()?.first

    /** How much traffic over it may cost, at this moment. */
    val reach: Reach
        get() {
            val caps = network?.let(networks::capabilities) ?: return Reach.NONE
            return UpdateRules.reach(
                connected = true,
                cellular = caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR),
                unmetered = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED),
            )
        }

    companion object {
        private const val WAIT_MILLIS = 5_000L

        /** Waits a few seconds for a network to show first. */
        fun <T> use(context: Context, look: (UnderlyingNetwork) -> T): T {
            val networks = PhysicalNetworks(context) { _, _ -> }
            networks.start()
            try {
                networks.waitForResolvers(WAIT_MILLIS)
                return look(UnderlyingNetwork(networks))
            } finally {
                networks.stop()
            }
        }

        /**
         * Calls `there` whenever a network of [Reach.FREE] comes up, for as long as the process
         * lives. While GrouPN's VPN is up, a job that waits for an unmetered network depends on what
         * Android counts the VPN as; this does not, and the VPN keeps the process alive then.
         */
        fun onFree(context: Context, there: () -> Unit) {
            val request = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                .build()
            val callback = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) = there()
            }
            context.getSystemService(ConnectivityManager::class.java).registerNetworkCallback(request, callback)
        }
    }
}

/** Keeps the core's sockets and names on `network`; on Android's default one for null. */
private class On(private val network: Network?) : UpdateNetwork {
    override fun bind(fd: Int): Boolean {
        val network = network ?: return true
        return runCatching { ParcelFileDescriptor.fromFd(fd).use { network.bindSocket(it.fileDescriptor) } }
            .onFailure { Log.w(TAG, "the update's socket stayed off its network: ${it.message}") }
            .isSuccess
    }

    override fun resolve(host: String): List<String> =
        runCatching { network?.getAllByName(host) ?: InetAddress.getAllByName(host) }
            .onFailure { Log.w(TAG, "$host has no address: ${it.message}") }
            .getOrNull()
            .orEmpty()
            .mapNotNull { it.hostAddress?.substringBefore('%') }
}

/**
 * The releases straight from GitHub over the network under the VPN, and through the VPN when that
 * fails, as on a computer: a network may block GitHub.
 */
class AndroidReleases(private val context: Context, private val appVersion: String) : Releases {
    override fun newest(): NewestRelease = UnderlyingNetwork.use(context) { under ->
        withFallback(under, again = { true }) { newestRelease(it, appVersion) }
    }

    /** A download begun on Wi-Fi ends with it, and never goes on over mobile data. */
    override fun download(folder: File, progress: (Long, Long?) -> Boolean): DownloadedRelease =
        UnderlyingNetwork.use(context) { under ->
            val free = under.reach == Reach.FREE
            var going = true
            fun stays() = !free || under.reach == Reach.FREE
            val watch = object : DownloadWatch {
                override fun progress(taken: ULong, total: ULong?): Boolean {
                    going = progress(taken.toLong(), total?.toLong()) && stays()
                    return going
                }
            }
            withFallback(under, again = { going && stays() }) { downloadRelease(it, appVersion, folder.path, watch) }
        }

    private fun <T> withFallback(under: UnderlyingNetwork, again: () -> Boolean, read: (UpdateNetwork) -> T): T = try {
        val network = under.network ?: throw UpdateException.Failed("no network")
        read(On(network))
    } catch (error: UpdateException.Failed) {
        if (!again() || !vpnIsDefault()) throw error
        Log.i(TAG, "reading the release directly failed: ${error.reason}; trying through the VPN")
        read(On(null))
    }

    private fun vpnIsDefault(): Boolean {
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        val caps = connectivity.getNetworkCapabilities(connectivity.activeNetwork) ?: return false
        return caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
    }
}

internal const val TAG = "GroupnUpdate"
