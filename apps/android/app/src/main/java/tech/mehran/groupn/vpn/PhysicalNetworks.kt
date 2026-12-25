package tech.mehran.groupn.vpn

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.concurrent.ConcurrentHashMap
import uniffi.mobile_core.PhysicalNetwork

/**
 * The networks under the VPN, as Android reports them: the core needs the physical network's
 * interface and resolvers, and an always-on start at boot needs to wait for them (M0.5).
 */
class PhysicalNetworks(
    context: Context,
    private val changed: (Network?, PhysicalNetwork?) -> Unit,
) {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val links = ConcurrentHashMap<Network, LinkProperties>()
    private val capabilities = ConcurrentHashMap<Network, NetworkCapabilities>()
    private val lock = Object()

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            capabilities[network] = caps
            report()
        }

        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            links[network] = properties
            report()
        }

        override fun onLost(network: Network) {
            links.remove(network)
            capabilities.remove(network)
            report()
        }
    }

    fun start() {
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        connectivity.registerNetworkCallback(request, callback)
    }

    fun stop() {
        runCatching { connectivity.unregisterNetworkCallback(callback) }
    }

    /** The network traffic should leave by: validated first, then Wi-Fi, Ethernet, mobile. */
    fun current(): Pair<Network, LinkProperties>? = links.entries
        .mapNotNull { (network, properties) -> capabilities[network]?.let { Triple(network, properties, it) } }
        .maxByOrNull { (_, _, caps) -> rank(caps) }
        ?.let { (network, properties, _) -> network to properties }

    fun capabilities(network: Network): NetworkCapabilities? = capabilities[network]

    /** Waits up to `millis` for a network with resolvers; true once there is one. */
    fun waitForResolvers(millis: Long): Boolean {
        val deadline = System.currentTimeMillis() + millis
        synchronized(lock) {
            while (current()?.second?.let(::resolvers).isNullOrEmpty()) {
                val left = deadline - System.currentTimeMillis()
                if (left <= 0) return false
                lock.wait(left)
            }
        }
        return true
    }

    /** Passes the network on: as it changes, and once the local network permission does. */
    fun report() {
        val now = current()
        changed(now?.first, now?.let { (network, properties) -> physical(properties, capabilities[network]) })
        synchronized(lock) { lock.notifyAll() }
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

    private fun resolvers(properties: LinkProperties): List<String> =
        properties.dnsServers.filterIsInstance<Inet4Address>().mapNotNull { it.hostAddress }

    private fun physical(properties: LinkProperties, caps: NetworkCapabilities?): PhysicalNetwork? {
        val name = properties.interfaceName ?: return null
        val index = runCatching { NetworkInterface.getByName(name)?.index }.getOrNull() ?: 0
        val gateway = properties.routes
            .firstOrNull { it.isDefaultRoute && it.gateway is Inet4Address }
            ?.gateway
            ?.hostAddress
        val addresses = properties.linkAddresses
            .filter { it.address is Inet4Address }
            .map { "${it.address.hostAddress}/${it.prefixLength}" }
        // On a network that is no LAN the core announces nothing and tries no peer directly.
        val isLan = LocalNetworkPermission.held.value && caps != null &&
            (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
        return PhysicalNetwork(name, index.toUInt(), resolvers(properties), gateway, addresses, isLan)
    }
}
