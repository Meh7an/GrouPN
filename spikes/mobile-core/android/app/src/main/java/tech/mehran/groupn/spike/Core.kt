package tech.mehran.groupn.spike

import android.util.Log
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import uniffi.mobile_core_spike.Tunnel

const val TAG = "GroupnSpike"
const val BUNDLE_FILE = "lab.groupn"

/** The one Rust core of the process; every call into it runs on one thread, in order. */
object Core {
    val tunnel: Tunnel by lazy { Tunnel() }
    private val calls: ExecutorService = Executors.newSingleThreadExecutor()

    fun run(name: String, call: () -> String) {
        calls.execute {
            val result = try {
                call()
            } catch (error: Exception) {
                "failed ${error.message}"
            }
            Log.i(TAG, "RESULT $name=$result")
        }
    }
}
