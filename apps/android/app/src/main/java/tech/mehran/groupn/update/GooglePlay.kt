package tech.mehran.groupn.update

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import tech.mehran.groupn.Strings
import tech.mehran.groupn.ui.StoreUpdates

/** The store, where it installed the app: its updates are its own. */
object GooglePlay {
    const val PACKAGE = "com.android.vending"

    /** Settings' Updates for an app that Google Play updates. */
    @Composable
    fun Updates() {
        val context = LocalContext.current
        StoreUpdates(Strings.storeUpdates(Strings.GOOGLE_PLAY), Strings.PLAY_UPDATES_BODY) { open(context) }
    }

    /** The app's page there, in the browser on a phone without the store. */
    private fun open(context: Context) {
        val inStore = Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=${context.packageName}")).setPackage(PACKAGE)
        val onWeb = Intent(Intent.ACTION_VIEW, Uri.parse("https://play.google.com/store/apps/details?id=${context.packageName}"))
        runCatching { context.startActivity(inStore) }.recoverCatching { context.startActivity(onWeb) }
    }
}
