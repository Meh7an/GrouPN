package tech.mehran.groupn.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

/** Settings' Updates in words, as the design has them. */
class UpdateTextTest {
    private val hour = 60 * 60 * 1000L
    private val now = 1_800_000_000_000L
    private val checked = UpdateState(checkedAt = now - 2 * hour)
    private val out = checked.copy(version = "0.3.2", size = 40_478_897)
    private val drops = "Installing closes GrouPN, and the VPN drops for a few seconds."

    private fun look(
        state: UpdateState,
        doing: Doing = Doing.Nothing,
        reach: Reach = Reach.FREE,
        permitted: Boolean = true,
        sdk: Int = 37,
    ) = UpdateText.look(state, doing, reach, permitted, sdk, "0.3.1", now)

    private fun says(title: String, body: String, action: UpdateAction, look: UpdateLook) {
        assertEquals(title, look.title)
        assertEquals(body, look.body)
        assertEquals(action, look.action)
    }

    @Test
    fun withNothingNewItOffersACheck() {
        says("You have the newest release", "Checked 2 h ago", UpdateAction.CHECK, look(checked))
        says("Not checked yet", "GrouPN looks for a new release about every 6 hours.", UpdateAction.CHECK, look(UpdateState()))
        says(
            "Couldn't check for a new release",
            "GitHub didn't answer. GrouPN tries again later, or check your connection and try now.",
            UpdateAction.CHECK,
            look(checked.copy(problem = Problem.CHECK)),
        )
    }

    @Test
    fun anInstalledUpdateIsNamedForADay() {
        val installed = checked.copy(installed = "0.3.1", installedAt = now - 5 * hour)
        says(
            "GrouPN 0.3.1 was installed 5 h ago",
            "You have the newest release. Checked 2 h ago",
            UpdateAction.CHECK,
            look(installed),
        )
        assertEquals("You have the newest release", look(installed.copy(installedAt = now - 24 * hour)).title)
    }

    @Test
    fun aReleaseSaysWhatItWaitsFor() {
        says(
            "GrouPN 0.3.2 is out",
            "It downloads on the next Wi-Fi network. Downloading now uses 40 MB of mobile data.",
            UpdateAction.DOWNLOAD,
            look(out, reach = Reach.METERED),
        )
        says(
            "GrouPN 0.3.2 is out",
            "Turn on automatic updates, or install it now. The download is 40 MB.",
            UpdateAction.INSTALL,
            look(out.copy(automatic = false)),
        )
        says(
            "GrouPN 0.3.2 is out",
            "Android doesn't let GrouPN install updates yet.",
            UpdateAction.ALLOW,
            look(out, permitted = false),
        )
        val ready = out.copy(ready = true)
        says(
            "GrouPN 0.3.2 is ready",
            "It installs when you're not using the phone. $drops",
            UpdateAction.INSTALL,
            look(ready),
        )
        val asks = "Android asks you before it installs. $drops"
        assertEquals(asks, look(ready, sdk = 30).body)
        assertEquals(asks, look(ready.copy(asks = true)).body)
        assertEquals(drops, look(ready.copy(automatic = false)).body)
    }

    @Test
    fun workGoingOnLeavesNothingToPress() {
        val checking = look(checked, Doing.Checking)
        says("Checking for a new release…", "Checked 2 h ago", UpdateAction.CHECK, checking)
        assertFalse(checking.enabled)

        val loading = look(out, Doing.Downloading(12_000_000, 40_000_000))
        says("Downloading GrouPN 0.3.2", "12 of 40 MB", UpdateAction.INSTALL, loading)
        assertEquals(0.3f, loading.progress!!, 0.001f)
        assertFalse(loading.enabled)
        assertNull(look(out, Doing.Downloading(0, null)).progress)

        val installing = look(out.copy(ready = true), Doing.Installing)
        says("Installing GrouPN 0.3.2", "The VPN is back in a few seconds.", UpdateAction.INSTALL, installing)
        assertFalse(installing.enabled)
    }

    @Test
    fun aFailureSaysWhatHappenedAndWhatToDo() {
        val ready = out.copy(ready = true)
        says(
            "Couldn't download GrouPN 0.3.2",
            "The connection was lost. GrouPN tries again on Wi-Fi.",
            UpdateAction.DOWNLOAD,
            look(out.copy(problem = Problem.DOWNLOAD)),
        )
        says(
            "Couldn't install GrouPN 0.3.2",
            "The phone is out of space. Free up 202 MB, then install it.",
            UpdateAction.INSTALL,
            look(out.copy(problem = Problem.SPACE)),
        )
        says(
            "GrouPN 0.3.2 wasn't installed",
            "The install was canceled. GrouPN 0.3.1 keeps running.",
            UpdateAction.INSTALL,
            look(ready.copy(problem = Problem.CANCELED)),
        )
        says(
            "GrouPN 0.3.2 wasn't installed",
            "Its file doesn't fit this app, so nothing changed. GrouPN 0.3.1 keeps running.",
            UpdateAction.CHECK,
            look(out.copy(problem = Problem.WRONG_FILE)),
        )
        says(
            "The newest release wasn't installed",
            "The release isn't signed by GrouPN, so nothing changed. GrouPN 0.3.1 keeps running.",
            UpdateAction.CHECK,
            look(checked.copy(problem = Problem.UNSIGNED)),
        )
    }

    @Test
    fun theSwitchSaysWhetherAndroidAsks() {
        assertEquals("Downloads on Wi-Fi, then Android asks you to install.", UpdateText.automatic(30))
        assertEquals("Downloads on Wi-Fi and installs while you're not using the phone.", UpdateText.automatic(31))
    }
}
