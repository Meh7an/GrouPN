package tech.mehran.groupn.vpn

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.util.Log
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * The physical network the phone uses now and its Wi-Fi name, for "Use GrouPN on" and the
 * Network card. One watch per process, shared by the screens and the VPN service. Android gives
 * Wi-Fi names only with precise location access, and from Android 12 only to a callback that
 * asks for them.
 */
object NetworkWatch {
    private const val TAG = "GroupnNetwork"
    private const val UNKNOWN_SSID = "<unknown ssid>"

    private val nowFlow = MutableStateFlow<NetworkNow>(NetworkNow.None)
    val now: StateFlow<NetworkNow> = nowFlow

    private val capabilities = ConcurrentHashMap<Network, NetworkCapabilities>()
    private var connectivity: ConnectivityManager? = null
    private var wifi: WifiManager? = null
    private var callback: ConnectivityManager.NetworkCallback? = null

    /** Starts watching, once per process. */
    @Synchronized
    fun start(context: Context) {
        if (callback != null) return
        val app = context.applicationContext
        connectivity = app.getSystemService(ConnectivityManager::class.java)
        wifi = app.getSystemService(WifiManager::class.java)
        register()
    }

    /** Watches again, so a location permission granted since then shows the Wi-Fi name. */
    @Synchronized
    fun refresh() {
        val manager = connectivity ?: return
        callback?.let { runCatching { manager.unregisterNetworkCallback(it) } }
        capabilities.clear()
        register()
    }

    private fun register() {
        val manager = connectivity ?: return
        val watching = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            object : ConnectivityManager.NetworkCallback(FLAG_INCLUDE_LOCATION_INFO) {
                override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = changed(network, caps)

                override fun onLost(network: Network) = lost(network)
            }
        } else {
            object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = changed(network, caps)

                override fun onLost(network: Network) = lost(network)
            }
        }
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        manager.registerNetworkCallback(request, watching)
        callback = watching
    }

    private fun changed(network: Network, caps: NetworkCapabilities) {
        capabilities[network] = caps
        report()
    }

    private fun lost(network: Network) {
        capabilities.remove(network)
        report()
    }

    /** The network traffic leaves by, ranked as [PhysicalNetworks] ranks them. */
    private fun report() {
        val best = capabilities.values.maxByOrNull(::rank)
        nowFlow.value = when {
            best == null -> NetworkNow.None
            best.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> NetworkNow.Wifi(wifiName(best))
            best.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> NetworkNow.Mobile
            else -> NetworkNow.Other
        }
    }

    private fun rank(caps: NetworkCapabilities): Int {
        var rank = 0
        if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)) rank += 8
        rank += when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> 3
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> 2
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> 1
            else -> 0
        }
        return rank
    }

    private fun wifiName(caps: NetworkCapabilities): String? {
        val fromCaps = (caps.transportInfo as? WifiInfo)?.ssid
        val ssid = fromCaps?.takeUnless { it == UNKNOWN_SSID }
            ?: if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) connectedName() else null
        return cleanName(ssid)
    }

    /** The name before Android 12. A failure must not end the process, and the VPN with it. */
    @Suppress("DEPRECATION")
    private fun connectedName(): String? = runCatching { wifi?.connectionInfo?.ssid }
        .onFailure { Log.w(TAG, "Android gave no Wi-Fi name: ${it.message}") }
        .getOrNull()

    /** A Wi-Fi name without Android's quotes; null when Android hides it. */
    fun cleanName(ssid: String?): String? {
        if (ssid.isNullOrEmpty() || ssid == UNKNOWN_SSID) return null
        return if (ssid.length >= 2 && ssid.startsWith('"') && ssid.endsWith('"')) ssid.substring(1, ssid.length - 1) else ssid
    }
}
