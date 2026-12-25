package tech.mehran.groupn.vpn

import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Android 17's runtime permission for the app's own sockets to local networks. Without it the
 * packets to a peer on the LAN are dropped with no error, so the phone doesn't announce itself.
 */
object LocalNetworkPermission {
    const val NAME = "android.permission.ACCESS_LOCAL_NETWORK"
    const val SDK = 37

    private val heldFlow = MutableStateFlow(true)

    /** Whether GrouPN may use the local network, as [refresh] last read it. */
    val held: StateFlow<Boolean> = heldFlow

    fun isHeld(context: Context): Boolean =
        Build.VERSION.SDK_INT < SDK || context.checkSelfPermission(NAME) == PackageManager.PERMISSION_GRANTED

    /** Reads it again: Android tells an app that was given a permission in its settings nothing. */
    fun refresh(context: Context) {
        heldFlow.value = isHeld(context)
    }
}
