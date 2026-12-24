package tech.mehran.groupn.update

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import tech.mehran.groupn.ui.theme.GroupnTheme

/** Settings' Updates in the build that updates itself. */
@RunWith(AndroidJUnit4::class)
class UpdatesSectionTest {
    @get:Rule
    val compose = createComposeRule()

    private val switched = mutableListOf<Boolean>()
    private val acted = mutableListOf<UpdateAction>()
    private val progress = SemanticsMatcher.keyIsDefined(SemanticsProperties.ProgressBarRangeInfo)

    private fun show(look: UpdateLook, automatic: Boolean = true, fontScale: Float = 1f) = compose.setContent {
        CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
            GroupnTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    UpdatesSection(look, automatic, UpdateText.automatic(37), switched::add, acted::add)
                }
            }
        }
    }

    @Test
    fun theSwitchAndTheActionWork() {
        show(UpdateLook("GrouPN 0.3.2 is out", "It downloads on the next Wi-Fi network.", UpdateAction.DOWNLOAD))
        compose.onNode(isToggleable()).assertIsOn().performClick()
        compose.onNodeWithText("Download now").assertIsEnabled().performClick()
        assertEquals(listOf(false), switched)
        assertEquals(listOf(UpdateAction.DOWNLOAD), acted)
    }

    @Test
    fun aRunningDownloadIsReadAsTextAndCannotBePressed() {
        show(UpdateLook("Downloading GrouPN 0.3.2", "12 of 40 MB", UpdateAction.INSTALL, enabled = false, progress = 0.3f), automatic = false)
        compose.onNode(isToggleable()).assertIsOff()
        compose.onNodeWithText("Downloading GrouPN 0.3.2").assertIsDisplayed()
        compose.onNodeWithText("Install now").assertIsNotEnabled().performClick()
        compose.onNode(progress).assertDoesNotExist()
        assertEquals(emptyList<UpdateAction>(), acted)
    }

    @Test
    fun largeTextStaysReachable() {
        show(
            UpdateLook(
                "GrouPN 0.3.2 is ready",
                "It installs when you're not using the phone. ${UpdateStrings.DROPS}",
                UpdateAction.INSTALL,
            ),
            fontScale = 2f,
        )
        compose.onNode(isToggleable()).assertHeightIsAtLeast(48.dp)
        compose.onNodeWithText("Install now").performScrollTo().assertIsDisplayed().assertHeightIsAtLeast(48.dp)
    }

    @Test
    fun theSheetSaysWhyAndHasBothAnswers() {
        val answers = mutableListOf<String>()
        compose.setContent { GroupnTheme { AllowSheet({ answers += "open" }, { answers += "not now" }) } }
        compose.onNodeWithText("Let GrouPN install its updates").assertIsDisplayed()
        compose.onNodeWithText("Not now").performClick()
        compose.onNodeWithText("Open Android settings").performClick()
        assertEquals(listOf("not now", "open"), answers)
    }

    /** The test app is a development build, which has another application id than the releases. */
    @Test
    fun aDevelopmentBuildOffersNoUpdate() {
        compose.setContent { GroupnTheme { AppUpdates.Section() } }
        compose.waitUntil(5_000) { compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Text)).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("This copy doesn't update itself").assertIsDisplayed()
        compose.onNode(isToggleable()).assertDoesNotExist()
    }
}
