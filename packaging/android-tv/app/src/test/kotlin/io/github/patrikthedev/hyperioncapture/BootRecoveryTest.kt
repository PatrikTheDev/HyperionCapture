package io.github.patrikthedev.hyperioncapture

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BootRecoveryTest {
    @Test fun onlyCurrentUnfinishedBootCanRestore() {
        assertTrue(RecoveryPolicy.eligible(7, 7, false, 1000, true, 0))
        assertFalse(RecoveryPolicy.eligible(6, 7, false, 1000, true, 0))
        assertFalse(RecoveryPolicy.eligible(-1, -1, false, 1000, true, 0))
        assertFalse(RecoveryPolicy.eligible(7, 7, true, 1000, true, 0))
    }

    @Test fun boundsTimeAndAttempts() {
        assertTrue(RecoveryPolicy.eligible(7, 7, false, 600_000, true, 2))
        assertFalse(RecoveryPolicy.eligible(7, 7, false, 600_001, true, 2))
        assertFalse(RecoveryPolicy.eligible(7, 7, false, 5000, false, 1))
        assertFalse(RecoveryPolicy.eligible(7, 7, false, 5000, true, 3))
    }

    @Test fun acceptsOnlyLocalWirelessPorts() {
        assertTrue(RecoveryPolicy.localPort(43749, true))
        assertFalse(RecoveryPolicy.localPort(43749, false))
        for (port in listOf(0, 22, 5555, 65536)) assertFalse(RecoveryPolicy.localPort(port, true))
    }
}
