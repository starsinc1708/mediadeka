package io.github.starsinc1708.mediadeka

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import androidx.annotation.OptIn
import androidx.core.net.toUri
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import java.io.Closeable
import java.io.FileInputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.Base64
import java.util.Collections
import java.util.Locale
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ScheduledThreadPoolExecutor
import java.util.concurrent.SynchronousQueue
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit

internal data class CastMediaPublication(val url: String, val contentType: String)

@OptIn(UnstableApi::class)
internal class CastMediaRelay(context: Context, receiverAddress: InetAddress) : Closeable {
    private val resolver = context.contentResolver
    private val peer = receiverAddress as? Inet4Address
        ?: throw IOException("Google Cast needs an IPv4 LAN receiver")
    private val relay = CastHttpRelay(localCastAddress(peer), peer)

    fun publish(items: List<MediaItem>): List<CastMediaPublication> {
        val keys = items.map { item ->
            item.localConfiguration?.uri?.takeIf(::isMediaStoreAudio)?.toString()
                ?: throw IOException("Google Cast needs a local MediaStore audio item")
        }
        return relay.publish(keys) { key ->
            val uri = key.toUri()
            val type = castAudioType(resolver.getType(uri))
                ?: throw IOException("The local item has no audio media type")
            CastRelaySource(type) { openMediaStoreAudio(resolver, uri) }
        }
    }

    fun retain(items: List<MediaItem>) {
        relay.retain(items.mapNotNull { it.localConfiguration?.uri?.toString() }.toSet())
    }

    override fun close() = relay.close()
}

private fun isMediaStoreAudio(uri: Uri): Boolean {
    if (uri.scheme != ContentResolver.SCHEME_CONTENT || uri.authority != MediaStore.AUTHORITY ||
        uri.encodedQuery != null || uri.encodedFragment != null
    ) return false
    val segments = uri.pathSegments
    return segments.size == 4 && segments[1] == "audio" && segments[2] == "media" &&
        segments[3].all { it in '0'..'9' } && (segments[3].toLongOrNull() ?: 0L) > 0L
}

private val AUDIO_TYPE = Regex("audio/[a-z0-9][a-z0-9.+_-]*")

private fun castAudioType(value: String?): String? = when (val type = value?.lowercase(Locale.ROOT)) {
    "application/ogg" -> "audio/ogg"
    "audio/x-flac" -> "audio/flac"
    "audio/x-m4a" -> "audio/mp4"
    "audio/x-wav", "audio/wave" -> "audio/wav"
    else -> type?.takeIf(AUDIO_TYPE::matches)
}

private fun openMediaStoreAudio(resolver: ContentResolver, uri: Uri): CastRelayFile {
    val descriptor = resolver.openFileDescriptor(uri, "r")
        ?: throw IOException("The local audio item is unavailable")
    val length = descriptor.statSize
    if (length <= 0L) {
        descriptor.close()
        throw IOException("The local audio item has no readable file length")
    }
    return CastRelayFile(length, ParcelFileDescriptor.AutoCloseInputStream(descriptor))
}

private fun localCastAddress(peer: Inet4Address): Inet4Address {
    if (peer.isAnyLocalAddress || peer.isLoopbackAddress || peer.isMulticastAddress) {
        throw IOException("Google Cast needs a unicast LAN receiver")
    }
    val peerBits = ipv4Bits(peer)
    val interfaces = NetworkInterface.getNetworkInterfaces()
        ?: throw IOException("No local network interfaces are available")
    val matches = Collections.list(interfaces).asSequence()
        .filter { it.isUp && !it.isLoopback }
        .flatMap { it.interfaceAddresses.asSequence() }
        .mapNotNull { link ->
            val address = link.address as? Inet4Address ?: return@mapNotNull null
            val prefix = link.networkPrefixLength.toInt()
            if (prefix !in 1..32 || address == peer || address.isAnyLocalAddress ||
                address.isLoopbackAddress || address.isMulticastAddress || link.broadcast == peer
            ) return@mapNotNull null
            val hostBits = 32 - prefix
            if (ipv4Bits(address).ushr(hostBits) == peerBits.ushr(hostBits)) address to prefix else null
        }
        .toList()
    val prefix = matches.maxOfOrNull { it.second }
    return matches.filter { it.second == prefix }.singleOrNull()?.first
        ?: throw IOException("No unique local IPv4 interface reaches the Google Cast receiver")
}

private fun ipv4Bits(address: Inet4Address): Int =
    address.address.fold(0) { bits, octet -> (bits shl 8) or (octet.toInt() and 0xff) }

internal data class CastRelayFile(val length: Long, val input: FileInputStream) : Closeable by input

internal data class CastRelaySource(val contentType: String, val open: () -> CastRelayFile)

private const val HEADER_LIMIT = 8 * 1024
private const val CLIENT_LIMIT = 4
private const val PUBLICATION_LIMIT = 20_000
private const val HEADER_TIMEOUT_MS = 5_000
private val IDLE_TIMEOUT_NANOS = TimeUnit.SECONDS.toNanos(10)

internal class CastHttpRelay(localAddress: Inet4Address, private val peer: Inet4Address) : Closeable {
    private val stateLock = Any()
    private val publishLock = Any()
    private val entriesByKey = mutableMapOf<String, Entry>()
    private val entriesByPath = mutableMapOf<String, Entry>()
    private val clients = mutableSetOf<Client>()
    private val random = SecureRandom()
    private var closed = false
    private val listener = bind(localAddress)
    private val origin = "http://" + localAddress.hostAddress + ":" + listener.localPort
    private val workers = ThreadPoolExecutor(
        CLIENT_LIMIT, CLIENT_LIMIT, 0, TimeUnit.MILLISECONDS, SynchronousQueue(),
        { task -> Thread(task, "mediadeka-cast-http").apply { isDaemon = true } },
    )
    private val watchdog = ScheduledThreadPoolExecutor(1) { task ->
        Thread(task, "mediadeka-cast-http-timeouts").apply { isDaemon = true }
    }

    init {
        watchdog.scheduleWithFixedDelay(::expireIdleClients, 1, 1, TimeUnit.SECONDS)
        Thread(::acceptClients, "mediadeka-cast-http-listener").apply { isDaemon = true }.start()
    }

    fun publish(keys: List<String>, resolve: (String) -> CastRelaySource): List<CastMediaPublication> =
        synchronized(publishLock) {
            if (keys.size > PUBLICATION_LIMIT) throw IOException("The Google Cast queue is too large")
            val known = synchronized(stateLock) {
                ensureOpen()
                entriesByKey.toMap()
            }
            val missing = keys.distinct().filterNot(known::containsKey)
            if (known.size + missing.size > PUBLICATION_LIMIT) {
                throw IOException("Too many active Google Cast publications")
            }
            val prepared = missing.associateWith(resolve)
            synchronized(stateLock) {
                ensureOpen()
                keys.map { key ->
                    val entry = entriesByKey.getOrPut(key) {
                        newEntry(prepared[key] ?: known.getValue(key).source).also { entriesByPath[it.path] = it }
                    }
                    CastMediaPublication(origin + entry.path, entry.source.contentType)
                }
            }
        }

    fun retain(keys: Set<String>) {
        val removedClients = synchronized(stateLock) {
            val entries = entriesByKey.iterator()
            while (entries.hasNext()) {
                val (key, entry) = entries.next()
                if (key !in keys) {
                    entries.remove()
                    entriesByPath.remove(entry.path)
                }
            }
            clients.filter { client -> client.path?.let { it !in entriesByPath } == true }
        }
        removedClients.forEach { closeQuietly(it.socket) }
    }

    override fun close() {
        val connections = synchronized(stateLock) {
            if (closed) return
            closed = true
            entriesByKey.clear()
            entriesByPath.clear()
            clients.toList().also { clients.clear() }
        }
        closeQuietly(listener)
        connections.forEach { closeQuietly(it.socket) }
        workers.shutdownNow()
        watchdog.shutdownNow()
    }

    private fun ensureOpen() {
        if (closed) throw IOException("The Google Cast media relay is closed")
    }

    private fun newEntry(source: CastRelaySource): Entry {
        val randomBytes = ByteArray(24).also(random::nextBytes)
        return Entry("/audio/" + Base64.getUrlEncoder().withoutPadding().encodeToString(randomBytes), source)
    }

    private fun acceptClients() {
        try {
            while (true) {
                val socket = listener.accept()
                if (socket.inetAddress != peer) {
                    closeQuietly(socket)
                    continue
                }
                val client = Client(socket)
                val accepted = synchronized(stateLock) { !closed && clients.size < CLIENT_LIMIT && clients.add(client) }
                if (!accepted) {
                    closeQuietly(socket)
                    continue
                }
                try {
                    workers.execute { serveClient(client) }
                } catch (_: RejectedExecutionException) {
                    finishClient(client)
                }
            }
        } catch (_: IOException) {
            close()
        }
    }

    private fun expireIdleClients() {
        val cutoff = System.nanoTime() - IDLE_TIMEOUT_NANOS
        val idle = synchronized(stateLock) { clients.filter { it.lastProgress - cutoff <= 0 } }
        idle.forEach { closeQuietly(it.socket) }
    }

    private fun finishClient(client: Client) {
        closeQuietly(client.socket)
        synchronized(stateLock) { clients.remove(client) }
    }

    private fun serveClient(client: Client) {
        try {
            serve(client)
        } catch (_: IOException) {
        } finally {
            finishClient(client)
        }
    }

    private fun serve(client: Client) {
        val socket = client.socket
        val output = socket.getOutputStream()
        val request = try {
            readRequest(socket) ?: return
        } catch (error: BadRequest) {
            writeResponse(output, error.status, 0L)
            return
        }
        val entry = synchronized(stateLock) {
            entriesByPath[request.target]?.also { client.path = it.path }
        }
        if (entry == null) {
            writeResponse(output, "404 Not Found", 0L)
            return
        }
        if (request.method != "GET" && request.method != "HEAD") {
            writeResponse(output, "405 Method Not Allowed", 0L, "Allow: GET, HEAD\r\n")
            return
        }
        client.lastProgress = System.nanoTime()
        val file = try {
            entry.source.open()
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
        if (file == null) {
            writeResponse(output, "404 Not Found", 0L)
            return
        }
        file.use {
            val length = it.length
            val ranges = request.ranges.takeIf { request.method == "GET" }.orEmpty()
            val selected = if (ranges.isEmpty()) 0L until length else byteRange(ranges.singleOrNull(), length)
            if (selected == null) {
                writeResponse(output, "416 Range Not Satisfiable", 0L, "Content-Range: bytes */$length\r\n")
                return
            }
            val sendBody = request.method == "GET"
            if (sendBody) it.input.channel.position(selected.first)
            val count = selected.last - selected.first + 1
            val headers = buildString {
                append("Content-Type: ${entry.source.contentType}\r\n")
                append("Accept-Ranges: bytes\r\n")
                if (ranges.isNotEmpty()) append("Content-Range: bytes ${selected.first}-${selected.last}/$length\r\n")
            }
            val status = if (ranges.isEmpty()) "200 OK" else "206 Partial Content"
            writeResponse(output, status, count, headers)
            if (sendBody) streamBody(client, it.input, output, count)
        }
    }

    private fun streamBody(client: Client, input: InputStream, output: OutputStream, count: Long) {
        var remaining = count
        val buffer = ByteArray(32 * 1024)
        while (remaining > 0 && !client.socket.isClosed) {
            val read = input.read(buffer, 0, minOf(remaining, buffer.size.toLong()).toInt())
            if (read <= 0) break
            output.write(buffer, 0, read)
            remaining -= read
            client.lastProgress = System.nanoTime()
        }
    }

    private data class Entry(val path: String, val source: CastRelaySource)

    private class Client(val socket: Socket) {
        @Volatile
        var lastProgress = System.nanoTime()
        var path: String? = null
    }

    private companion object {
        fun bind(address: Inet4Address): ServerSocket {
            require(!address.isAnyLocalAddress)
            val socket = ServerSocket()
            try {
                socket.bind(InetSocketAddress(address, 0), CLIENT_LIMIT)
                return socket
            } catch (error: Exception) {
                closeQuietly(socket)
                throw error
            }
        }
    }
}

private val HTTP_TOKEN = Regex("[!#$%&'*+.^_`|~0-9A-Za-z-]+")
private val RANGE_PATTERN = Regex("bytes=([0-9]*)-([0-9]*)", RegexOption.IGNORE_CASE)

private data class CastHttpRequest(val method: String, val target: String, val ranges: List<String>)

private class BadRequest(val status: String = "400 Bad Request") : Exception()

private fun readRequest(socket: Socket): CastHttpRequest? {
    val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(HEADER_TIMEOUT_MS.toLong())
    val stream = socket.getInputStream()
    val header = ByteArray(HEADER_LIMIT)
    var offset = 0
    var window = 0
    while (offset < header.size) {
        val remaining = deadline - System.nanoTime()
        if (remaining <= 0L) return null
        socket.soTimeout = TimeUnit.NANOSECONDS.toMillis(remaining).toInt().coerceAtLeast(1)
        val count = stream.read(header, offset, header.size - offset)
        if (count < 0 || System.nanoTime() - deadline >= 0) return null
        for (index in offset until offset + count) {
            val byte = header[index].toInt()
            if (byte !in 32..126 && byte != 9 && byte != 10 && byte != 13) throw BadRequest()
            window = (window shl 8) or byte
            if (window == 0x0d0a0d0a) return parseRequest(String(header, 0, index - 3, Charsets.US_ASCII))
        }
        offset += count
    }
    throw BadRequest("431 Request Header Fields Too Large")
}

private fun parseRequest(header: String): CastHttpRequest {
    val lines = header.split("\r\n")
    val requestLine = lines.first().split(' ')
    if (requestLine.size != 3 || !HTTP_TOKEN.matches(requestLine[0]) ||
        !requestLine[1].startsWith('/') || requestLine[1].any { it.code < 33 } ||
        requestLine[2] !in listOf("HTTP/1.0", "HTTP/1.1")
    ) throw BadRequest()
    val headers = lines.drop(1).map { line ->
        val separator = line.indexOf(':')
        if (separator <= 0) throw BadRequest()
        val name = line.substring(0, separator)
        val value = line.substring(separator + 1).trim(' ', '\t')
        if (!HTTP_TOKEN.matches(name) || value.any { it.code < 32 && it != '\t' }) throw BadRequest()
        name.lowercase(Locale.ROOT) to value
    }.groupBy({ it.first }, { it.second })
    val hosts = headers["host"].orEmpty()
    if ((requestLine[2] == "HTTP/1.1" && hosts.isEmpty()) ||
        hosts.size > 1 || hosts.any(String::isBlank) ||
        "transfer-encoding" in headers || headers["content-length"]?.let { it != listOf("0") } == true
    ) throw BadRequest()
    return CastHttpRequest(requestLine[0], requestLine[1], headers["range"].orEmpty())
}

private fun byteRange(value: String?, length: Long): LongRange? {
    val match = value?.let(RANGE_PATTERN::matchEntire) ?: return null
    val (first, last) = match.destructured
    if (first.isEmpty()) {
        if (last.isEmpty()) return null
        val suffix = rangeNumber(last).coerceAtMost(length)
        return (length - suffix until length).takeUnless(LongRange::isEmpty)
    }
    val start = rangeNumber(first)
    val end = if (last.isEmpty()) length - 1 else rangeNumber(last).coerceAtMost(length - 1)
    return (start..end).takeUnless(LongRange::isEmpty)
}

private fun rangeNumber(value: String): Long =
    value.trimStart('0').ifEmpty { "0" }.toLongOrNull() ?: Long.MAX_VALUE

private fun writeResponse(output: OutputStream, status: String, length: Long, headers: String = "") {
    val response = "HTTP/1.1 $status\r\n" +
        "Connection: close\r\nCache-Control: no-store\r\nContent-Length: $length\r\n" +
        "Access-Control-Allow-Origin: *\r\n" +
        "Access-Control-Expose-Headers: Accept-Ranges, Content-Length, Content-Range\r\n" +
        headers + "\r\n"
    output.write(response.toByteArray(Charsets.US_ASCII))
}

private fun closeQuietly(resource: Closeable) {
    try {
        resource.close()
    } catch (_: IOException) {
    }
}
