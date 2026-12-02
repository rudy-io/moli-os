package org.moli.auto

import java.net.URI

object Policy {
    val telemetryFields = setOf("speed", "odometer", "coolant", "adapter_voltage", "vidange_km_left")
    fun measurements(values: Map<String, Double>) = values.filter { (name, value) -> name in telemetryFields && value.isFinite() }
    fun serverSpeed(value: Double?, sourceTimestamp: Long, online: Boolean, now: Long): Double? = value?.takeIf { it.isFinite() && online && fresh(sourceTimestamp, now) }?.coerceAtLeast(0.0)
    fun endpoint(value: String, loopback: Boolean = false): Boolean = runCatching {
        val uri = URI(value)
        uri.host != null && uri.userInfo == null && uri.query == null && uri.fragment == null &&
            (uri.scheme == "https" || loopback && uri.scheme == "http" && uri.host in setOf("127.0.0.1", "localhost"))
    }.getOrDefault(false)
    fun actionId(id: String) = Regex("[a-z0-9_-]{1,32}").matches(id)
    fun fresh(received: Long, now: Long) = received > 0 && now >= received && now - received < 20_000
    fun result(status: Int, ok: Boolean) = if (status == 202) "pending" else if (status in 200..299 && ok) "success" else "error"
    fun packageName(value: String) = Regex("[a-zA-Z][a-zA-Z0-9_]*(\\.[a-zA-Z0-9_]+)+").matches(value)
}
