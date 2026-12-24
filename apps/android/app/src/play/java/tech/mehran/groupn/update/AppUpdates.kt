package tech.mehran.groupn.update

import android.content.Context
import android.content.Intent
import androidx.compose.runtime.Composable

/**
 * Google Play updates this build, and its rules let no app from the store update itself another
 * way: the updater is in the other build's object of the same name.
 */
object AppUpdates {
    @Suppress("UNUSED_PARAMETER")
    fun start(context: Context) = Unit

    @Suppress("UNUSED_PARAMETER")
    fun follow(context: Context, intent: Intent): Boolean = false

    @Composable
    fun Section() = GooglePlay.Updates()

    @Composable
    fun Sheets() = Unit
}
