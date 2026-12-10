package org.moli.auto

import java.net.HttpURLConnection
import java.net.URL

object Http {
    private val deadlines = java.util.concurrent.Executors.newScheduledThreadPool(2) { task -> Thread(task, "moli-http-deadline").apply { isDaemon = true } }
    fun request(url: String, body: String? = null, limit: Int = 262_144, budgetMs: Long = if (limit == 65_536) 45_000 else 10_000): Pair<Int, String> {
        val connection = URL(url).openConnection() as HttpURLConnection
        val deadline = System.nanoTime() + budgetMs * 1_000_000
        val timeout = deadlines.schedule({ connection.disconnect() }, budgetMs, java.util.concurrent.TimeUnit.MILLISECONDS)
        fun remaining(): Int { val millis = (deadline - System.nanoTime()) / 1_000_000; if (millis <= 0) throw java.net.SocketTimeoutException("Request deadline exceeded"); return minOf(millis, if (limit == 65_536) 45_000 else 5_000).toInt() }
        return try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = remaining()
            connection.readTimeout = remaining()
            connection.requestMethod = if (body == null) "GET" else "POST"
            connection.setRequestProperty("Accept", "application/json")
            if (body != null) { connection.doOutput = true; connection.setRequestProperty("Content-Type", "application/json"); connection.setFixedLengthStreamingMode(body.toByteArray(Charsets.UTF_8).size); connection.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) } }
            connection.readTimeout = remaining()
            val status = connection.responseCode
            remaining()
            val stream = if (status in 200..299) connection.inputStream else connection.errorStream
            val bytes = stream?.use { input ->
                val output = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(8192)
                while (true) { connection.readTimeout = remaining(); val count = input.read(buffer); remaining(); if (count < 0) break; require(output.size() + count <= limit); output.write(buffer, 0, count) }
                output.toByteArray()
            } ?: byteArrayOf()
            require(bytes.size <= limit)
            status to String(bytes, Charsets.UTF_8)
        } finally { timeout.cancel(false); connection.disconnect() }
    }
}
