package tech.mehran.groupn.vpn

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Whether Android's Private DNS is set to one provider: Android then asks that provider alone, so no
 * peer's name reaches the VPN. Every network says it, GrouPN's own VPN too, and names the provider
 * only in that mode.
 */
object PrivateDns {
    private val hasProviderFlow = MutableStateFlow(false)
    val hasProvider: StateFlow<Boolean> = hasProviderFlow

    private var callback: ConnectivityManager.NetworkCallback? = null

    /** Starts watching, once per process. */
    @Synchronized
    fun start(context: Context) {
        if (callback != null) return
        val watching = object : ConnectivityManager.NetworkCallback() {
            override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
                hasProviderFlow.value = properties.privateDnsServerName != null
            }
        }
        context.applicationContext.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(watching)
        callback = watching
    }
}
