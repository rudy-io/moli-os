package org.moli.auto

/** A confirmation expires while queued, and is invalidated by navigation or configuration changes. */
class PendingAction(private val id: String, private val epoch: Long, private val confirmedAt: Long) {
    fun dispatch(currentEpoch: Long, active: Boolean, advertised: Set<String>, received: Long, now: Long, send: () -> Unit): Boolean {
        if (currentEpoch != epoch || !active || id !in advertised || !Policy.fresh(received, now) || now < confirmedAt || now - confirmedAt >= 5_000) return false
        send()
        return true
    }
}
