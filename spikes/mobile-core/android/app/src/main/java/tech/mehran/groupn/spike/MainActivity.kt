package tech.mehran.groupn.spike

import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import tech.mehran.groupn.spike.ui.theme.MyApplicationTheme

/**
 * Buttons for the manual test, and `am start --es cmd <name>` commands for scripted runs; every
 * result goes to logcat as a `RESULT name=value` line under the GroupnSpike tag.
 */
class MainActivity : ComponentActivity() {
    private val consent =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            if (result.resultCode == RESULT_OK) {
                startVpn()
            } else {
                Log.i(TAG, "RESULT consent=refused")
            }
        }

    // Android 17 blocks an app's own sockets to its local networks without it: the lab hub on
    // the Wi-Fi's subnet, and overlay peers on the TUN's.
    private val localNetwork =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            Log.i(TAG, "RESULT local_network=${if (granted) "granted" else "refused"}")
            if (granted) connect()
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MyApplicationTheme {
                Scaffold(modifier = Modifier.fillMaxSize()) { innerPadding ->
                    Column(
                        modifier = Modifier.padding(innerPadding).padding(16.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text("GrouPN M0.5 spike. Results are in logcat (tag $TAG).")
                        Button(onClick = { connect() }) { Text("Connect") }
                        Button(onClick = { disconnect() }) { Text("Disconnect") }
                        Button(onClick = { stats() }) { Text("Log stats") }
                        Button(onClick = { bench(DEFAULT_PEER, upload = false, 10) }) {
                            Text("Download from the hub, 10 s")
                        }
                        Button(onClick = { bench(DEFAULT_PEER, upload = true, 10) }) {
                            Text("Upload to the hub, 10 s")
                        }
                    }
                }
            }
        }
        handle(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent) {
        when (intent.getStringExtra("cmd")) {
            "connect" -> connect()
            "disconnect" -> disconnect()
            "stats" -> stats()
            "bench" -> bench(
                intent.getStringExtra("peer") ?: DEFAULT_PEER,
                intent.getBooleanExtra("upload", false),
                intent.getIntExtra("seconds", 10),
            )
            "lookup" -> {
                val name = intent.getStringExtra("name") ?: "www.example.com"
                Core.run("lookup") { Core.tunnel.lookup(name).joinToString(",") }
            }
            "connect_time" -> {
                val target = intent.getStringExtra("target") ?: DEFAULT_PEER
                Core.run("connect_time") { "%.1f ms".format(Core.tunnel.connectTime(target)) }
            }
        }
    }

    private fun connect() {
        if (checkSelfPermission(LOCAL_NETWORK) != PackageManager.PERMISSION_GRANTED) {
            localNetwork.launch(LOCAL_NETWORK)
            return
        }
        val request = VpnService.prepare(this)
        if (request == null) startVpn() else consent.launch(request)
    }

    private fun startVpn() {
        startService(
            Intent(this, SpikeVpnService::class.java).setAction(SpikeVpnService.ACTION_START),
        )
    }

    private fun disconnect() {
        startService(
            Intent(this, SpikeVpnService::class.java).setAction(SpikeVpnService.ACTION_STOP),
        )
    }

    private fun stats() {
        Core.run("stats") { Core.tunnel.stats().toString() }
    }

    private fun bench(peer: String, upload: Boolean, seconds: Int) {
        val name = if (upload) "bench_up" else "bench_down"
        Core.run(name) { "%.1f Mbps".format(Core.tunnel.bench(peer, upload, seconds.toUInt())) }
    }

    companion object {
        const val DEFAULT_PEER = "10.66.0.1:5201"
        const val LOCAL_NETWORK = "android.permission.ACCESS_LOCAL_NETWORK"
    }
}
