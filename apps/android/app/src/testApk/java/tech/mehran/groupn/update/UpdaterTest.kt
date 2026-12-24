package tech.mehran.groupn.update

import java.io.File
import java.io.IOException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import uniffi.mobile_core.DownloadedRelease
import uniffi.mobile_core.NewestRelease
import uniffi.mobile_core.UpdateException

/** The updater from a check to Android's answer, with a phone and releases made up for it. */
class UpdaterTest {
    @get:Rule
    val temporary = TemporaryFolder()

    private val own = AppPackage("tech.mehran.groupn", "0.3.1", 3_001, setOf("aa"))
    private val phone = SomePhone()
    private val releases = SomeReleases()
    private lateinit var folder: File
    private lateinit var updater: Updater

    private class SomePhone : Phone {
        var clock = 1_000_000L
        var network = Reach.FREE
        var allowed = true
        var screenOn = false
        var space = Long.MAX_VALUE
        var holds: AppPackage? = null
        var notifications = true
        var refusal: Exception? = null
        val done = mutableListOf<String>()
        private var sessions = 0

        override fun now() = clock
        override fun reach() = network
        override fun permitted() = allowed
        override fun inUse() = screenOn
        override fun freeSpace() = space
        override fun read(apk: File) = holds
        override fun installedAt() = 777L

        override fun install(apk: File, byHand: Boolean, opened: (Int) -> Unit) {
            sessions += 1
            opened(sessions)
            refusal?.let { throw it }
            done += if (byHand) "install by hand" else "install"
        }

        override fun abandon(session: Int) {
            done += "abandon $session"
        }

        override fun keepChecking() {
            done += "keep checking"
        }

        override fun awaitWifi() {
            done += "await wifi"
        }

        override fun awaitIdle() {
            done += "await idle"
        }

        override fun cancelPlans() {
            done += "cancel plans"
        }

        override fun tellPermission(version: String) = notifications.also { if (it) done += "tell permission $version" }
        override fun tellReady(version: String) = notifications.also { if (it) done += "tell ready $version" }

        override fun clearNotices() {
            done += "clear notices"
        }

        override fun log(message: String) = Unit

        /** What was done since the last look. */
        fun take(): List<String> = done.toList().also { done.clear() }
    }

    private class SomeReleases : Releases {
        var version = "0.3.2"
        var newer = true
        var checkFails: UpdateException? = null
        var downloadFails: UpdateException? = null
        var downloads = 0
        var during: () -> Unit = {}

        override fun newest(): NewestRelease {
            checkFails?.let { throw it }
            return NewestRelease(version, newer, 40uL)
        }

        override fun download(folder: File, progress: (Long, Long?) -> Boolean): DownloadedRelease {
            downloads += 1
            during()
            if (!progress(20, 40)) throw UpdateException.Failed("stopped")
            downloadFails?.let { throw it }
            val file = File(folder, "GrouPN-$version-arm64.apk")
            file.writeText("the APK")
            return DownloadedRelease(version, file.path)
        }
    }

    @Before
    fun setUp() {
        folder = File(temporary.root, "update")
        phone.holds = own.copy(versionName = "0.3.2", versionCode = 3_002)
        updater = updater()
    }

    private fun updater(own: AppPackage = this.own, sdk: Int = 37) =
        Updater(UpdateStateFile(File(folder, "state")), folder, own, sdk, releases, phone)

    private fun apks() = folder.listFiles().orEmpty().map { it.name }.filter { it.endsWith(".apk") }

    @Test
    fun aReleaseIsDownloadedOnWifiAndInstalledWhileThePhoneIsNotInUse() {
        updater.check(byHand = false)
        assertEquals("0.3.2", updater.state.value.version)
        assertTrue(updater.state.value.ready)
        assertEquals(listOf("update.apk"), apks())
        assertEquals("await idle", phone.take().last())

        phone.screenOn = true
        assertFalse(updater.installIdle())
        assertTrue(phone.take().isEmpty())

        phone.screenOn = false
        assertTrue(updater.installIdle())
        assertEquals(listOf("install"), phone.take())
        assertEquals(1, updater.state.value.session)
        assertEquals(Doing.Installing, updater.doing.value)
    }

    @Test
    fun theNextVersionTakesInItsOwnInstall() {
        updater.check(byHand = false)
        updater.installIdle()

        val after = updater(own.copy(versionName = "0.3.2", versionCode = 3_002))
        after.started()
        val state = after.state.value
        assertEquals("0.3.2", state.installed)
        assertEquals(777L, state.installedAt)
        assertNull(state.version)
        assertNull(state.session)
        assertTrue(apks().isEmpty())
        assertTrue("clear notices" in phone.take())
    }

    @Test
    fun aVersionInstalledByHandIsNotTheUpdatersDoing() {
        updater.check(byHand = false)
        val after = updater(own.copy(versionName = "0.3.4", versionCode = 3_004))
        after.started()
        assertNull(after.state.value.installed)
        assertNull(after.state.value.version)
        assertTrue(apks().isEmpty())
    }

    @Test
    fun aSessionOfAnEarlierProcessIsAbandoned() {
        updater.check(byHand = false)
        updater.installIdle()
        phone.take()
        val again = updater()
        again.started()
        assertNull(again.state.value.session)
        assertTrue(again.state.value.ready)
        assertEquals(listOf("abandon 1", "keep checking"), phone.take())
    }

    @Test
    fun anApkThatIsGoneIsDownloadedAgain() {
        updater.check(byHand = false)
        File(folder, "update.apk").delete()
        val again = updater()
        again.started()
        assertFalse(again.state.value.ready)
        again.goOn()
        assertEquals(2, releases.downloads)
        assertTrue(again.state.value.ready)
    }

    @Test
    fun mobileDataIsUsedOnlyWhenTheUserSaysSo() {
        phone.network = Reach.METERED
        updater.check(byHand = true)
        assertEquals(0, releases.downloads)
        assertEquals("await wifi", phone.take().last())
        assertTrue(updater.waitsForWifi())

        updater.download()
        assertEquals(1, releases.downloads)
        assertTrue(updater.state.value.ready)
        assertFalse(updater.waitsForWifi())
    }

    @Test
    fun withoutThePermissionItAsksOncePerReleaseAndDownloadsNothing() {
        phone.allowed = false
        updater.check(byHand = false)
        assertEquals("tell permission 0.3.2", phone.take().last())
        updater.check(byHand = false)
        updater.goOn()
        updater.installNow()
        assertFalse(phone.take().any { it.startsWith("tell") || it.startsWith("install") })
        assertEquals(0, releases.downloads)

        releases.version = "0.3.3"
        updater.check(byHand = false)
        assertEquals("tell permission 0.3.3", phone.take().last())

        phone.allowed = true
        phone.holds = own.copy(versionName = "0.3.3", versionCode = 3_003)
        updater.goOn()
        assertTrue(updater.state.value.ready)
    }

    @Test
    fun aUserNotToldIsToldLater() {
        phone.allowed = false
        phone.notifications = false
        updater.check(byHand = false)
        assertFalse(updater.state.value.permissionTold)
        phone.notifications = true
        updater.goOn()
        assertTrue(updater.state.value.permissionTold)
    }

    @Test
    fun anOldAndroidIsAskedThroughOneNotification() {
        updater = updater(sdk = 30)
        updater.check(byHand = false)
        assertEquals("tell ready 0.3.2", phone.take().last())
        updater.check(byHand = false)
        assertTrue(updater.installIdle())
        assertTrue(phone.take().isEmpty())
        updater.installNow()
        assertEquals("install by hand", phone.take().last())
    }

    @Test
    fun whenAndroidWantsToAskInTheBackgroundTheUserIsTold() {
        updater.check(byHand = false)
        updater.installIdle()
        phone.take()
        updater.answered(1, Answer.WOULD_ASK)
        assertEquals(listOf("abandon 1", "tell ready 0.3.2"), phone.take())
        assertTrue(updater.state.value.asks)
        assertNull(updater.state.value.session)
        assertEquals(Doing.Nothing, updater.doing.value)
    }

    @Test
    fun aNoToAndroidsQuestionIsNotAskedAgain() {
        updater.check(byHand = false)
        updater.installNow()
        updater.answered(1, Answer.ASKING)
        updater.answered(1, Answer.CANCELED)
        assertEquals(Problem.CANCELED, updater.state.value.problem)
        phone.take()
        updater.check(byHand = false)
        assertTrue(updater.installIdle())
        assertTrue(phone.take().isEmpty())
        assertTrue("the user may still install it", updater.state.value.ready)
    }

    @Test
    fun anAnswerOnAnEarlierSessionChangesNothing() {
        updater.check(byHand = false)
        updater.installNow()
        updater.installNow()
        assertEquals(2, updater.state.value.session)
        updater.answered(1, Answer.CANCELED)
        assertNull(updater.state.value.problem)
        assertEquals(2, updater.state.value.session)
    }

    @Test
    fun aSecondTryWaitsOutAndroidsPause() {
        updater.check(byHand = false)
        updater.installIdle()
        val again = updater()
        again.started()
        phone.clock += UpdateRules.TRY_GAP_MILLIS - 1
        assertFalse(again.installIdle())
        phone.clock += 1
        assertTrue(again.installIdle())
        assertEquals("install", phone.take().last())
    }

    @Test
    fun aFileThatIsNotTheReleaseIsNeverHandedToAndroid() {
        val good = phone.holds!!
        val wrong = listOf(
            null,
            good.copy(id = "tech.mehran.other"),
            good.copy(certificates = setOf("bb")),
            good.copy(versionCode = 3_001),
            good.copy(versionName = "0.3.3"),
        )
        wrong.forEach { holds ->
            phone.holds = holds
            updater.check(byHand = true)
            assertEquals("$holds", Problem.WRONG_FILE, updater.state.value.problem)
            assertFalse(updater.state.value.ready)
            assertTrue(apks().isEmpty())
            updater.installIdle()
        }
        assertFalse(phone.take().any { it.startsWith("install") })

        val before = releases.downloads
        updater.check(byHand = false)
        assertEquals("not downloaded again by itself", before, releases.downloads)
        phone.holds = good
        updater.check(byHand = true)
        assertTrue(updater.state.value.ready)
    }

    @Test
    fun aRefusedReleaseSaysWhy() {
        releases.checkFails = UpdateException.Unsigned("bad signature")
        updater.check(byHand = false)
        assertEquals(Problem.UNSIGNED, updater.state.value.problem)

        releases.checkFails = null
        releases.downloadFails = UpdateException.WrongFile("bad checksum")
        updater.check(byHand = false)
        assertEquals(Problem.WRONG_FILE, updater.state.value.problem)
        assertFalse(updater.state.value.ready)

        releases.version = "0.3.3"
        releases.downloadFails = UpdateException.Unsigned("bad signature")
        updater.check(byHand = false)
        assertEquals(Problem.UNSIGNED, updater.state.value.problem)
    }

    @Test
    fun aFailedCheckKeepsTheReleaseAndSaysSoOnlyWithoutOne() {
        releases.checkFails = UpdateException.Failed("offline")
        updater.check(byHand = false)
        assertEquals(Problem.CHECK, updater.state.value.problem)
        assertNull(updater.state.value.checkedAt)

        releases.checkFails = null
        updater.check(byHand = false)
        assertNull(updater.state.value.problem)
        releases.checkFails = UpdateException.Failed("offline")
        updater.check(byHand = false)
        assertTrue(updater.state.value.ready)
    }

    @Test
    fun aLostDownloadIsTriedAgainOnWifi() {
        releases.downloadFails = UpdateException.Failed("reset")
        updater.check(byHand = false)
        assertEquals(Problem.DOWNLOAD, updater.state.value.problem)
        assertEquals("await wifi", phone.take().last())
        releases.downloadFails = null
        updater.goOn()
        assertNull(updater.state.value.problem)
        assertTrue(updater.state.value.ready)
    }

    @Test
    fun aStoppedDownloadIsNoProblem() {
        releases.during = { updater.stopDownload() }
        updater.check(byHand = false)
        assertNull(updater.state.value.problem)
        assertFalse(updater.state.value.ready)
        assertEquals(Doing.Nothing, updater.doing.value)
        assertEquals("await wifi", phone.take().last())
    }

    @Test
    fun switchingOffDuringADownloadEndsIt() {
        releases.during = { updater.setAutomatic(false) }
        updater.check(byHand = false)
        assertFalse(updater.state.value.automatic)
        assertFalse(updater.state.value.ready)
        assertNull(updater.state.value.problem)
        assertFalse(updater.waitsForWifi())
        assertEquals(listOf("cancel plans", "clear notices"), phone.take().takeLast(2))
    }

    @Test
    fun switchedOffItChecksButWaitsForTheUser() {
        updater.setAutomatic(false)
        updater.check(byHand = false)
        assertEquals("0.3.2", updater.state.value.version)
        assertEquals(0, releases.downloads)
        phone.take()
        updater.installNow()
        assertEquals("install by hand", phone.take().last())
        assertEquals(1, releases.downloads)
    }

    @Test
    fun aFullPhoneSaysSoAndTriesLater() {
        phone.space = 199
        updater.check(byHand = false)
        assertEquals(Problem.SPACE, updater.state.value.problem)
        assertEquals(0, releases.downloads)
        phone.space = 200
        updater.goOn()
        assertTrue(updater.state.value.ready)

        phone.refusal = IOException("no room")
        updater.installNow()
        assertEquals(Problem.SPACE, updater.state.value.problem)
        assertNull(updater.state.value.session)
        phone.refusal = SecurityException("no")
        updater.installNow()
        assertEquals(Problem.INSTALL, updater.state.value.problem)
        assertEquals(Doing.Nothing, updater.doing.value)
    }

    @Test
    fun aReleaseThatCameOutSinceTheCheckIsTakenAsItself() {
        phone.network = Reach.METERED
        updater.check(byHand = false)
        releases.version = "0.3.3"
        phone.holds = own.copy(versionName = "0.3.3", versionCode = 3_003)
        updater.download()
        assertEquals("0.3.3", updater.state.value.version)
        assertTrue(updater.state.value.ready)
    }

    @Test
    fun aNewerReleaseReplacesTheOneThatWaits() {
        updater.check(byHand = false)
        phone.take()
        releases.version = "0.3.3"
        phone.holds = own.copy(versionName = "0.3.3", versionCode = 3_003)
        updater.check(byHand = false)
        assertEquals("0.3.3", updater.state.value.version)
        assertEquals(2, releases.downloads)
        assertEquals(listOf("cancel plans", "clear notices", "await idle"), phone.take())
    }

    @Test
    fun aWithdrawnReleaseIsForgotten() {
        updater.check(byHand = false)
        releases.newer = false
        releases.version = "0.3.1"
        updater.check(byHand = false)
        assertNull(updater.state.value.version)
        assertTrue(apks().isEmpty())
    }
}
