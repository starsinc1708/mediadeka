package io.github.starsinc1708.mediadeka

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import java.io.ByteArrayOutputStream

data class LyricLine(val text: String, val timestampMs: Long?)

class LocalLyrics(context: Context) {
    private val app = context.applicationContext
    private val bindings = app.getSharedPreferences("local_lyrics", Context.MODE_PRIVATE)

    fun source(mediaId: String): Uri? = bindings.getString(mediaId, null)?.let(Uri::parse)

    fun remember(mediaId: String, uri: Uri) {
        require(mediaId.isNotBlank() && uri.scheme == ContentResolver.SCHEME_CONTENT)
        val previous = source(mediaId)
        app.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        bindings.edit().putString(mediaId, uri.toString()).apply()
        if (previous != null && previous != uri && previous.toString() !in bindings.all.values) {
            runCatching {
                app.contentResolver.releasePersistableUriPermission(previous, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        }
    }

    fun read(uri: Uri): List<LyricLine> {
        require(uri.scheme == ContentResolver.SCHEME_CONTENT)
        val input = app.contentResolver.openInputStream(uri) ?: error("Lyrics could not be opened")
        return input.use {
            val bytes = ByteArrayOutputStream()
            val chunk = ByteArray(8192)
            while (true) {
                val count = input.read(chunk)
                if (count < 0) break
                require(bytes.size() + count <= MAX_LYRICS_BYTES)
                bytes.write(chunk, 0, count)
            }
            parseLocalLyrics(bytes.toByteArray().decodeToString(throwOnInvalidSequence = true))
        }
    }
}

private const val MAX_LYRICS_BYTES = 1024 * 1024
private const val MAX_TIMED_LINES = 10_000
private val timeTag = Regex("\\[(\\d{1,4}):([0-5]\\d)(?:[.:](\\d{1,3}))?]")
private val offsetTag = Regex("\\[offset:([+-]?\\d{1,8})]", RegexOption.IGNORE_CASE)

internal fun parseLocalLyrics(text: String): List<LyricLine> {
    val normalized = text.removePrefix("\uFEFF")
    val offset = offsetTag.find(normalized)?.groupValues?.get(1)?.toLongOrNull() ?: 0L
    val timed = ArrayList<LyricLine>()
    for (line in normalized.lineSequence()) {
        var index = 0
        val stamps = ArrayList<Long>()
        while (true) {
            val tag = timeTag.matchAt(line, index) ?: break
            val minutes = tag.groupValues[1].toLong()
            val seconds = tag.groupValues[2].toLong()
            val fraction = tag.groupValues[3].padEnd(3, '0').toLong()
            stamps.add(((minutes * 60L + seconds) * 1000L + fraction + offset).coerceAtLeast(0L))
            index = tag.range.last + 1
        }
        val content = line.substring(index).trim()
        if (content.isNotEmpty()) {
            for (stamp in stamps) {
                if (timed.size == MAX_TIMED_LINES) break
                timed.add(LyricLine(content, stamp))
            }
        }
        if (timed.size == MAX_TIMED_LINES) break
    }
    if (timed.isNotEmpty()) return timed.sortedBy(LyricLine::timestampMs)
    return normalized.trim().lineSequence().take(MAX_TIMED_LINES)
        .filter { it.isNotBlank() }
        .map { LyricLine(it.trim(), null) }
        .toList()
}

fun activeLyricLine(lines: List<LyricLine>, positionMs: Long): Int {
    if (lines.firstOrNull()?.timestampMs == null) return -1
    var lower = 0
    var upper = lines.size
    while (lower < upper) {
        val middle = (lower + upper) ushr 1
        val start = lines[middle].timestampMs ?: break
        if (start <= positionMs) lower = middle + 1 else upper = middle
    }
    return lower - 1
}
