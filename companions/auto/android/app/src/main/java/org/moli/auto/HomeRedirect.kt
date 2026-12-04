package org.moli.auto

import android.accessibilityservice.AccessibilityService
import android.content.Intent
import android.view.accessibility.AccessibilityEvent
import android.os.SystemClock

/** Opt-in compatibility for head units whose physical HOME key launches a vendor activity. */
class HomeRedirect : AccessibilityService() {
    private var last = 0L
    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event?.eventType != AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) return
        val c = Settings(this).config().optJSONObject("homeRedirect") ?: return
        if (!c.optBoolean("enabled", false)) return
        val pkg = c.optString("package"); val activity = c.optString("activity")
        if (!Policy.packageName(pkg) || pkg == packageName || activity.isBlank()) return
        if (event.packageName?.toString() != pkg || event.className?.toString() != activity) return
        val now = SystemClock.elapsedRealtime()
        if (now - last < 2_000) return
        last = now
        startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
    }
    override fun onInterrupt() = Unit
}
