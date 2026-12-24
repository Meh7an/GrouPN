package tech.mehran.groupn.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Which copies update themselves, over which network, and which files they take. */
class UpdateRulesTest {
    private val release = "tech.mehran.groupn"
    private val own = AppPackage(release, "0.3.1", 3_001, setOf("aa"))
    private val next = AppPackage(release, "0.3.2", 3_002, setOf("aa"))

    @Test
    fun aStoreThatInstalledTheAppUpdatesIt() {
        assertEquals(Source.FromStore("com.android.vending"), UpdateRules.source(release, release, "com.android.vending", null))
        assertEquals(Source.FromStore("com.example.store"), UpdateRules.source(release, release, "com.example.store", 2))
    }

    @Test
    fun aCopyInstalledByHandOrByItselfUpdatesItself() {
        assertEquals(Source.Releases, UpdateRules.source(release, release, null, null))
        assertEquals(Source.Releases, UpdateRules.source(release, release, "com.google.android.packageinstaller", 4))
        assertEquals(Source.Releases, UpdateRules.source(release, release, release, 2))
    }

    @Test
    fun aDevelopmentBuildHasNoUpdates() {
        assertEquals(Source.Nowhere, UpdateRules.source("$release.debug", release, null, null))
    }

    @Test
    fun aMeteredWifiCountsAsMobileData() {
        assertEquals(Reach.FREE, UpdateRules.reach(connected = true, cellular = false, unmetered = true))
        assertEquals(Reach.METERED, UpdateRules.reach(connected = true, cellular = false, unmetered = false))
        assertEquals(Reach.METERED, UpdateRules.reach(connected = true, cellular = true, unmetered = true))
        assertEquals(Reach.NONE, UpdateRules.reach(connected = false, cellular = false, unmetered = true))
    }

    @Test
    fun onlyTheReleaseItselfFits() {
        assertTrue(UpdateRules.fits(own, next, "0.3.2"))
        assertFalse(UpdateRules.fits(own, null, "0.3.2"))
        assertFalse("another version than the release", UpdateRules.fits(own, next, "0.3.3"))
        assertFalse("another app", UpdateRules.fits(own, next.copy(id = "$release.debug"), "0.3.2"))
        assertFalse("another certificate", UpdateRules.fits(own, next.copy(certificates = setOf("bb")), "0.3.2"))
        assertFalse("one more certificate", UpdateRules.fits(own, next.copy(certificates = setOf("aa", "bb")), "0.3.2"))
        assertFalse("the same version code", UpdateRules.fits(own, next.copy(versionCode = 3_001), "0.3.2"))
        assertFalse("an older version code", UpdateRules.fits(own, next.copy(versionCode = 3_000), "0.3.2"))
        val unsigned = own.copy(certificates = emptySet())
        assertFalse("no certificate at all", UpdateRules.fits(unsigned, next.copy(certificates = emptySet()), "0.3.2"))
    }

    @Test
    fun versionsCompareByNumber() {
        assertTrue(UpdateRules.newer("0.10.0", "0.9.9"))
        assertTrue(UpdateRules.newer("1.0.0", "0.9.9"))
        assertFalse(UpdateRules.newer("0.3.1", "0.3.1"))
        assertFalse(UpdateRules.newer("0.3.0", "0.3.1"))
        assertFalse(UpdateRules.newer("0.3", "0.3.1"))
        assertFalse(UpdateRules.newer("0.3.2", null))
    }

    @Test
    fun aTryJustBeforeMakesAndroidAsk() {
        val tried = UpdateState(triedAt = 100_000)
        assertTrue(UpdateRules.tooSoon(tried, 100_000))
        assertTrue(UpdateRules.tooSoon(tried, 139_999))
        assertFalse(UpdateRules.tooSoon(tried, 140_000))
        assertFalse("a clock set back", UpdateRules.tooSoon(tried, 50_000))
        assertFalse(UpdateRules.tooSoon(UpdateState(), 100_000))
    }

    @Test
    fun theNextStepFollowsTheStateTheNetworkAndThePhone() {
        val out = UpdateState(version = "0.3.2")
        val ready = out.copy(ready = true)
        fun next(state: UpdateState, reach: Reach = Reach.FREE, permitted: Boolean = true, sdk: Int = 37) =
            UpdateRules.next(state, reach, permitted, sdk)

        assertEquals(Next.NOTHING, next(UpdateState()))
        assertEquals(Next.DOWNLOAD, next(out))
        assertEquals(Next.AWAIT_WIFI, next(out, Reach.METERED))
        assertEquals(Next.AWAIT_WIFI, next(out, Reach.NONE))
        assertEquals(Next.AWAIT_IDLE, next(ready, Reach.METERED))
        assertEquals(Next.TELL_READY, next(ready, sdk = 30))
        assertEquals(Next.AWAIT_IDLE, next(ready, sdk = 31))
        assertEquals(Next.TELL_READY, next(ready.copy(asks = true)))
        assertEquals(Next.NOTHING, next(ready.copy(asks = true, readyTold = true)))
        assertEquals(Next.TELL_PERMISSION, next(out, permitted = false))
        assertEquals(Next.NOTHING, next(out.copy(permissionTold = true), permitted = false))
        assertEquals(Next.NOTHING, next(ready.copy(session = 7)))
        assertEquals(Next.NOTHING, next(out.copy(automatic = false)))
        assertEquals(Next.NOTHING, next(ready.copy(automatic = false)))
        listOf(Problem.INSTALL, Problem.CANCELED, Problem.UNSIGNED, Problem.WRONG_FILE).forEach { problem ->
            assertEquals("$problem", Next.NOTHING, next(ready.copy(problem = problem)))
        }
        listOf(Problem.CHECK, Problem.DOWNLOAD, Problem.SPACE).forEach { problem ->
            assertEquals("$problem", Next.DOWNLOAD, next(out.copy(problem = problem)))
        }
    }
}
