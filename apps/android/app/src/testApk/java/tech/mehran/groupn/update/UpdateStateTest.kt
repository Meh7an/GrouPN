package tech.mehran.groupn.update

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The state file, and what a check changes in the state. */
class UpdateStateTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val full = UpdateState(
        automatic = false,
        checkedAt = 1_800_000_000_000,
        problem = Problem.CANCELED,
        version = "0.3.2",
        size = 40_478_897,
        ready = true,
        asks = true,
        permissionTold = true,
        readyTold = true,
        session = 12,
        triedAt = 1_800_000_000_001,
        installed = "0.3.1",
        installedAt = 1_799_000_000_000,
    )

    @Test
    fun everythingIsReadBackAsItWasWritten() {
        val file = File(folder.root, "update/state")
        UpdateStateFile(file).write(full)
        assertEquals(full, UpdateStateFile(file).read())
        UpdateStateFile(file).write(UpdateState())
        assertEquals(UpdateState(), UpdateStateFile(file).read())
        assertFalse("no half-written file stays", File(file.path + ".new").exists())
    }

    @Test
    fun aMissingOrBrokenFileIsANewState() {
        val file = File(folder.root, "state")
        assertEquals(UpdateState(), UpdateStateFile(file).read())
        file.writeText("automatic=perhaps\nchecked_at=soon\nproblem=NOISE\nsize=big\nsession=\nfuture=1\n")
        assertEquals(UpdateState(), UpdateStateFile(file).read())
        file.writeBytes(byteArrayOf(0, 1, 2, '\\'.code.toByte(), 'u'.code.toByte(), 'z'.code.toByte()))
        assertEquals(UpdateState(), UpdateStateFile(file).read())
    }

    @Test
    fun aNewerReleaseForgetsTheOneBefore() {
        val found = full.found("0.3.3", 41, now = 9)
        assertEquals(
            UpdateState(
                automatic = false,
                checkedAt = 9,
                version = "0.3.3",
                size = 41,
                triedAt = full.triedAt,
                installed = "0.3.1",
                installedAt = full.installedAt,
            ),
            found,
        )
    }

    @Test
    fun theSameReleaseKeepsWhatIsKnownOfIt() {
        assertEquals(full.copy(checkedAt = 9), full.found("0.3.2", null, now = 9))
        assertNull(full.copy(problem = Problem.CHECK).found("0.3.2", null, now = 9).problem)
        assertNull(full.copy(problem = Problem.UNSIGNED).found("0.3.2", null, now = 9).problem)
        assertEquals(Problem.WRONG_FILE, full.copy(problem = Problem.WRONG_FILE).found("0.3.2", null, now = 9).problem)
    }

    @Test
    fun nothingNewerLeavesNoRelease() {
        val state = full.upToDate(now = 9)
        assertNull(state.version)
        assertNull(state.problem)
        assertNull(state.session)
        assertFalse(state.ready)
        assertEquals("0.3.1", state.installed)
        assertFalse(state.automatic)
    }
}
