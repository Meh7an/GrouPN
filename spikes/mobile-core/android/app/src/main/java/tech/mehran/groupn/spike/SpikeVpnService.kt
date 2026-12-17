package tech.mehran.groupn.spike

import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.VpnService
import android.util.Log
import java.io.File
import java.net.Inet4Address
import uniffi.mobile_core_spike.Host
import uniffi.mobile_core_spike.TunRequest

/** Hands the TUN to the Rust core; started by the app, by always-on, or again by the system. */
class SpikeVpnService : VpnService() {
    private val host = object : Host {
        override fun protect(fd: Int): Boolean = this@SpikeVpnService.protect(fd)

        override fun openTun(request: TunRequest): Int = establish(request)

        override fun log(line: String) {
            Log.i(TAG, line)
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            Core.run("disconnect") {
                Core.tunnel.stop()
                stopSelf()
                "ok"
            }
            return START_NOT_STICKY
        }
        Log.i(TAG, "start by ${intent?.action ?: "a restart with no intent"}")
        Core.run("connect") { connect() }
        return START_STICKY
    }

    override fun onRevoke() {
        Core.run("revoke") {
            Core.tunnel.stop()
            "ok"
        }
        super.onRevoke()
    }

    override fun onDestroy() {
        Log.i(TAG, "service destroyed")
        super.onDestroy()
    }

    private fun connect(): String {
        val bundle = File(filesDir, BUNDLE_FILE)
        if (!bundle.exists()) {
            stopSelf()
            return "failed no bundle in the app's files"
        }
        // An always-on start at boot can come before the network has its addresses and routes.
        var waited = 0
        while (physicalResolvers().isEmpty() && waited < NETWORK_WAIT_SECONDS) {
            Thread.sleep(1000)
            waited++
        }
        Log.i(TAG, "physical network ready after ${waited}s")
        var failure = ""
        repeat(CONNECT_ATTEMPTS) { attempt ->
            try {
                Core.tunnel.start(bundle.readText(), host, physicalResolvers(), DIRECT_NAMES)
                return if (attempt == 0) "ok" else "ok after ${attempt + 1} attempts"
            } catch (error: Exception) {
                failure = error.message.orEmpty()
                Thread.sleep(3000)
            }
        }
        stopSelf()
        return "failed $failure"
    }

    private fun physicalNetwork(): Network? {
        val connectivity = getSystemService(ConnectivityManager::class.java)
        @Suppress("DEPRECATION")
        return connectivity.allNetworks.firstOrNull { network ->
            val capabilities = connectivity.getNetworkCapabilities(network)
            capabilities != null &&
                capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
                !capabilities.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        }
    }

    private fun physicalResolvers(): List<String> {
        val physical = physicalNetwork() ?: return emptyList()
        val connectivity = getSystemService(ConnectivityManager::class.java)
        val links = connectivity.getLinkProperties(physical) ?: return emptyList()
        return links.dnsServers.filterIsInstance<Inet4Address>().mapNotNull { it.hostAddress }
    }

    private fun establish(request: TunRequest): Int {
        return try {
            val builder = Builder().setSession("GrouPN spike").setMtu(request.mtu.toInt())
            request.addresses.forEach { text ->
                val (address, prefix) = network(text)
                builder.addAddress(address, prefix)
            }
            request.routes.forEach { text ->
                val (address, prefix) = network(text)
                builder.addRoute(address, prefix)
            }
            request.dnsServers.forEach { builder.addDnsServer(it) }
            builder.establish()?.detachFd() ?: -1
        } catch (error: Exception) {
            Log.e(TAG, "establish failed: ${error.message}")
            -1
        }
    }

    private fun network(text: String): Pair<String, Int> {
        val (address, prefix) = text.split('/')
        return address to prefix.toInt()
    }

    companion object {
        const val ACTION_START = "tech.mehran.groupn.spike.START"
        const val ACTION_STOP = "tech.mehran.groupn.spike.STOP"

        /** Names sent direct, so DNS through `protect` is exercised whatever the hub supports. */
        val DIRECT_NAMES = listOf("example.com")

        const val NETWORK_WAIT_SECONDS = 30
        const val CONNECT_ATTEMPTS = 3
    }
}
