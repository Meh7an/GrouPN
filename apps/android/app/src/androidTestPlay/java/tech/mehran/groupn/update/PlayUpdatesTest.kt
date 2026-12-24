package tech.mehran.groupn.update

import android.content.pm.PackageManager
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import tech.mehran.groupn.ui.theme.GroupnTheme

/** Settings' Updates in the build that Google Play updates. */
@RunWith(AndroidJUnit4::class)
class PlayUpdatesTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun googlePlayUpdatesTheApp() {
        compose.setContent { GroupnTheme { AppUpdates.Section() } }
        compose.onNodeWithText("Google Play updates GrouPN").assertIsDisplayed()
        compose.onNodeWithText("Open Google Play").assertHasClickAction()
        compose.onNode(isToggleable()).assertDoesNotExist()
        compose.onNodeWithText("Check now").assertDoesNotExist()
    }

    @Test
    fun theAppMayNotInstallOthers() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val asked = context.packageManager
            .getPackageInfo(context.packageName, PackageManager.GET_PERMISSIONS)
            .requestedPermissions
            .orEmpty()
        assertFalse(asked.any { "INSTALL_PACKAGES" in it || "UPDATE_PACKAGES" in it })
    }
}
