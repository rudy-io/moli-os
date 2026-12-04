package org.moli.auto

import org.junit.Assert.*
import org.junit.Test
import java.net.ServerSocket
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class HttpTest {
    @Test fun tricklingResponseCannotOccupyWorkerIndefinitely() {
        val server = ServerSocket(0, 1, java.net.InetAddress.getByName("127.0.0.1"))
        val sender = Executors.newSingleThreadExecutor()
        val job = sender.submit {
            runCatching { server.accept().use { socket ->
                val reader = socket.getInputStream().bufferedReader()
                while (!reader.readLine().isNullOrEmpty()) { }
                val out = socket.getOutputStream(); out.write("HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n".toByteArray()); out.flush()
                repeat(100) { out.write(32); out.flush(); Thread.sleep(80) }
            } }
        }
        val start = System.nanoTime()
        try { Http.request("http://127.0.0.1:${server.localPort}/", budgetMs = 250); fail("Expected a deadline failure") } catch (_: java.io.IOException) { }
        assertTrue("Absolute deadline should stop trickling responses", TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - start) < 2_000)
        server.close(); job.cancel(true); sender.shutdownNow()
    }
}
