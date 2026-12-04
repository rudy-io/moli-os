package org.moli.auto

import org.junit.Assert.*
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class PendingActionTest {
    @Test fun queuedConfirmationCannotSurvivePauseServerChangeExpiryOrRevocation() {
        for (scenario in listOf("pause", "server", "expiry", "revoke", "stale", "valid")) {
            val executor = Executors.newSingleThreadExecutor()
            val blocked = CountDownLatch(1); val release = CountDownLatch(1)
            executor.submit { blocked.countDown(); release.await(2, TimeUnit.SECONDS) }
            assertTrue(blocked.await(2, TimeUnit.SECONDS))
            var epoch = 1L; var active = true; var allowed = setOf("lamp"); var received = 100L; var now = 200L
            val sends = AtomicInteger(0); val command = PendingAction("lamp", epoch, now)
            val result = executor.submit<Boolean> { command.dispatch(epoch, active, allowed, received, now) { sends.incrementAndGet() } }
            when (scenario) { "pause" -> active = false; "server" -> epoch++; "expiry" -> now = 5_200; "revoke" -> allowed = emptySet(); "stale" -> received = 0 }
            release.countDown()
            assertEquals(scenario == "valid", result.get(2, TimeUnit.SECONDS))
            assertEquals(if (scenario == "valid") 1 else 0, sends.get())
            executor.shutdownNow()
        }
    }
    @Test fun nativeCopilotAllowlistNeverContainsLocation() {
        val safe = Policy.measurements(mapOf("speed" to 0.0, "coolant" to 82.0, "latitude" to 42.0, "longitude" to 3.0, "gps_accuracy" to 8.0, "private" to 5.0))
        assertEquals(mapOf("speed" to 0.0, "coolant" to 82.0), safe)
    }
    @Test fun oldStationarySampleRemainsUnknownAcrossPolls() {
        for (now in listOf(100_000L, 105_000L)) assertNull(Policy.serverSpeed(0.0, 40_000, true, now))
        assertNull(Policy.serverSpeed(0.0, 100_000, false, 100_001))
        assertNull(Policy.serverSpeed(0.0, 100_002, true, 100_001))
        assertEquals(0.0, Policy.serverSpeed(0.0, 100_000, true, 100_001))
    }
}
