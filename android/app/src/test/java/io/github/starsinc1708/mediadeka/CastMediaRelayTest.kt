package io.github.starsinc1708.mediadeka

import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketException
import java.net.URI
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class CastMediaRelayTest {
    @get:Rule
    val temporary = TemporaryFolder()

    @Test
    fun servesSilentAudioWithCorsAndExactByteRanges() {
        val audio = silentWave()
        val bytes = audio.readBytes()
        CastHttpRelay(local, local).use { relay ->
            val url = relay.publish(listOf("track")) { source(audio) }.single().url
            val full = request(url, headers = "Origin: https://receiver.example\r\n")
            assertEquals(200, full.status)
            assertEquals("audio/wav", full.header("Content-Type"))
            assertEquals(bytes.size.toString(), full.header("Content-Length"))
            assertEquals("bytes", full.header("Accept-Ranges"))
            assertEquals("no-store", full.header("Cache-Control"))
            assertEquals("*", full.header("Access-Control-Allow-Origin"))
            assertTrue(full.header("Access-Control-Expose-Headers").contains("Content-Range"))
            assertArrayEquals(bytes, full.body)

            val head = request(url, method = "HEAD", headers = "Range: bytes=0-8\r\n")
            assertEquals(200, head.status)
            assertEquals(bytes.size.toString(), head.header("Content-Length"))
            assertArrayEquals(ByteArray(0), head.body)

            assertRange(url, "bytes=4-10", 4, 10, bytes)
            assertRange(url, "bytes=31-", 31, bytes.lastIndex, bytes)
            assertRange(url, "bytes=-85", bytes.size - 85, bytes.lastIndex, bytes)
            assertRange(url, "bytes=2-999999999999999999999", 2, bytes.lastIndex, bytes)
        }
    }

    @Test
    fun rejectsMalformedRequestsAndRanges() {
        val audio = silentWave()
        CastHttpRelay(local, local).use { relay ->
            val url = relay.publish(listOf("track")) { source(audio) }.single().url
            val requests = listOf(
                "Range: bytes=100000-\r\n", "Range: bytes=6-3\r\n", "Range: bytes=-0\r\n",
                "Range: bytes=0-3,5-7\r\n", "Range: bytes=0-3\r\nRange: bytes=5-7\r\n",
                "Range: seconds=0-5\r\n", "Range: bytes=+0-2\r\n",
            )
            for (headers in requests) {
                val response = request(url, headers = headers)
                assertEquals(headers, 416, response.status)
                assertEquals("bytes */${audio.length()}", response.header("Content-Range"))
                assertEquals("0", response.header("Content-Length"))
                assertArrayEquals(ByteArray(0), response.body)
            }
            assertEquals(400, request(url, headers = "Content-Length: 4\r\n").status)
            assertEquals(400, request(url, headers = "Transfer-Encoding: chunked\r\n").status)
            assertEquals(400, request(url, headers = "Range : bytes=0-\r\n").status)
            assertEquals(431, request(url, headers = "X-Large: " + "x".repeat(8192) + "\r\n").status)
            assertEquals("GET, HEAD", request(url, method = "POST").header("Allow"))
            assertEquals(405, request(url, method = "OPTIONS").status)
            assertEquals(404, request(url + "?download=other").status)
        }
    }

    @Test
    fun keepsActiveCapabilitiesUntilRetainedQueueChangesAndClosesTheListener() {
        val audio = silentWave()
        val relay = CastHttpRelay(local, local)
        val firstUrl = relay.use {
            val first = it.publish(listOf("first")) { source(audio) }.single()
            val (retained, second) = it.publish(listOf("first", "second")) { source(audio) }
            assertEquals(first, retained)
            assertNotEquals(first.url, second.url)
            assertEquals(200, request(first.url).status)
            assertEquals(200, request(second.url).status)
            assertEquals(404, request(first.url + "/extra").status)

            it.retain(setOf("second"))
            assertEquals(404, request(first.url).status)
            assertEquals(200, request(second.url).status)
            val publishedAgain = it.publish(listOf("first")) { source(audio) }.single()
            assertNotEquals(first.url, publishedAgain.url)
            assertEquals(200, request(publishedAgain.url).status)
            first.url
        }
        relay.close()
        assertThrows(IOException::class.java) { connect(firstUrl).close() }
        assertThrows(IOException::class.java) { relay.publish(listOf("another")) { source(audio) } }
    }

    @Test
    fun refusesOtherPeerBeforeReadingItsRequest() {
        val audio = silentWave()
        CastHttpRelay(local, ipv4("127.0.0.2")).use { relay ->
            val url = relay.publish(listOf("track")) { source(audio) }.single().url
            connect(url).use { socket ->
                assertEquals(-1, socket.getInputStream().read())
            }
        }
    }

    @Test
    fun retainingAnEmptyQueueStopsAnInProgressTransfer() {
        val audio = silentWave(sampleCount = 32 * 1024 * 1024)
        CastHttpRelay(local, local).use { relay ->
            val url = relay.publish(listOf("track")) { source(audio) }.single().url
            connect(url).use { socket ->
                sendRequest(socket, url)
                val input = socket.getInputStream()
                assertEquals('H'.code, input.read())
                relay.retain(emptySet())
                val buffer = ByteArray(32 * 1024)
                var delivered = 1L
                try {
                    while (true) {
                        val read = input.read(buffer)
                        if (read == -1) break
                        delivered += read
                    }
                } catch (_: SocketException) {
                }
                assertTrue(delivered < audio.length())
            }
            assertEquals(404, request(url).status)
        }
    }

    private fun assertRange(url: String, range: String, first: Int, last: Int, bytes: ByteArray) {
        val response = request(url, headers = "Range: $range\r\n")
        assertEquals(206, response.status)
        assertEquals("bytes $first-$last/${bytes.size}", response.header("Content-Range"))
        assertEquals((last - first + 1).toString(), response.header("Content-Length"))
        assertArrayEquals(bytes.copyOfRange(first, last + 1), response.body)
    }

    private fun request(url: String, method: String = "GET", headers: String = ""): Response =
        connect(url).use { socket ->
            sendRequest(socket, url, method, headers)
            val raw = socket.getInputStream().readBytes()
            val end = raw.toString(Charsets.ISO_8859_1).indexOf("\r\n\r\n")
            assertTrue("missing HTTP response", end >= 0)
            val lines = raw.copyOfRange(0, end).toString(Charsets.US_ASCII).split("\r\n")
            Response(lines.first().split(" ")[1].toInt(), lines.drop(1), raw.copyOfRange(end + 4, raw.size))
        }

    private fun connect(url: String): Socket {
        val uri = URI(url)
        return Socket().apply {
            soTimeout = 2_000
            try {
                connect(InetSocketAddress(uri.host, uri.port), 2_000)
            } catch (error: IOException) {
                close()
                throw error
            }
        }
    }

    private fun sendRequest(socket: Socket, url: String, method: String = "GET", headers: String = "") {
        val uri = URI(url)
        val query = uri.rawQuery?.let { "?$it" }.orEmpty()
        val request = "$method ${uri.rawPath}$query HTTP/1.1\r\nHost: ${uri.authority}\r\n$headers\r\n"
        socket.getOutputStream().write(request.toByteArray(Charsets.US_ASCII))
    }

    private fun silentWave(sampleCount: Int = 256): File {
        val file = temporary.newFile()
        val sampleBytes = sampleCount * 2
        val header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("RIFF".toByteArray(Charsets.US_ASCII))
            putInt(sampleBytes + 36)
            put("WAVEfmt ".toByteArray(Charsets.US_ASCII))
            putInt(16)
            putShort(1)
            putShort(1)
            putInt(8_000)
            putInt(16_000)
            putShort(2)
            putShort(16)
            put("data".toByteArray(Charsets.US_ASCII))
            putInt(sampleBytes)
        }
        RandomAccessFile(file, "rw").use {
            it.write(header.array())
            it.setLength(header.capacity().toLong() + sampleBytes)
        }
        return file
    }

    private fun source(file: File) = CastRelaySource("audio/wav") { CastRelayFile(file.length(), file.inputStream()) }

    private data class Response(val status: Int, val headers: List<String>, val body: ByteArray) {
        fun header(name: String): String = headers.single { it.startsWith("$name: ") }.substringAfter(": ")
    }

    private companion object {
        val local = ipv4("127.0.0.1")

        fun ipv4(value: String) = InetAddress.getByName(value) as Inet4Address
    }
}
