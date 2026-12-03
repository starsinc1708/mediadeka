package io.github.starsinc1708.mediadeka

import android.content.Context
import android.os.Handler
import android.util.Log
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import com.google.android.gms.cast.CastStatusCodes
import com.google.android.gms.cast.MediaInfo
import com.google.android.gms.cast.MediaLoadRequestData
import com.google.android.gms.cast.MediaMetadata
import com.google.android.gms.cast.MediaQueueData
import com.google.android.gms.cast.MediaQueueItem
import com.google.android.gms.cast.MediaSeekOptions
import com.google.android.gms.cast.MediaStatus
import com.google.android.gms.cast.framework.CastSession
import com.google.android.gms.cast.framework.media.RemoteMediaClient
import java.io.IOException
import java.util.UUID
import java.util.concurrent.Executor
import kotlin.math.abs

internal data class CastPlaybackSnapshot(
    val items: List<MediaItem>,
    val index: Int,
    val positionMs: Long,
    val prepared: Boolean,
    val playing: Boolean,
    val ended: Boolean = false,
) {
    val phonePositionMs: Long get() = if (ended) 0L else positionMs
}

internal class CastPlaybackRequests {
    @Volatile var generation = 0L
        private set
    @Volatile var closed = false
        private set

    fun advance(): Long = ++generation

    fun accepts(revision: Long): Boolean = !closed && generation == revision

    fun close() {
        closed = true
    }
}

internal enum class CastLoadOutcome { WAITING, READY, FAILED }

internal fun castLoadOutcome(
    acknowledged: Boolean,
    itemMatches: Boolean,
    playerState: Int,
    idleReason: Int,
    requestedPositionMs: Long,
    receivedPositionMs: Long,
): CastLoadOutcome = when {
    !acknowledged || !itemMatches -> CastLoadOutcome.WAITING
    playerState == MediaStatus.PLAYER_STATE_PLAYING -> CastLoadOutcome.FAILED
    playerState == MediaStatus.PLAYER_STATE_IDLE && idleReason == MediaStatus.IDLE_REASON_ERROR -> CastLoadOutcome.FAILED
    playerState != MediaStatus.PLAYER_STATE_PAUSED -> CastLoadOutcome.WAITING
    abs(receivedPositionMs - requestedPositionMs) > 2_000L -> CastLoadOutcome.FAILED
    else -> CastLoadOutcome.READY
}

@OptIn(UnstableApi::class)
internal class CastPlaybackRoute(
    private val context: Context,
    val session: CastSession,
    private val remote: RemoteMediaClient,
    private val handler: Handler,
    private val worker: Executor,
    initial: CastPlaybackSnapshot,
    private val changed: () -> Unit,
    private val failed: (CastPlaybackRoute) -> Unit,
) {
    private data class Entry(val item: MediaItem, val id: String = UUID.randomUUID().toString())
    private class Load(val from: Int, val until: Int, val entry: Entry, val positionMs: Long) {
        var acknowledged = false
    }

    private val receiverAddress = session.castDevice?.inetAddress
    private var entries = initial.items.map(::Entry)
    private var index = initial.index.takeIf { it in entries.indices } ?: 0
    private var positionMs = initial.positionMs
    private var durationMs = C.TIME_UNSET
    private var playbackState = if (initial.ended) Player.STATE_ENDED else Player.STATE_IDLE
    private var playing = initial.playing
    private var seekable = false
    private var load: Load? = null
    private var loadedFrom = 0
    private var loadedUntil = 0
    private var appendPending = false
    private var hasSentMedia = false
    private var transportOperation: Any? = null
    private var seekOperation: Any? = null
    private var seekDiscontinuityMs: Long? = null
    private val requests = CastPlaybackRequests()
    @Volatile private var relay: CastMediaRelay? = null
    val closed: Boolean get() = requests.closed

    private val statusCallback = object : RemoteMediaClient.Callback() {
        override fun onStatusUpdated() = updateStatus()
    }
    private val progressListener = RemoteMediaClient.ProgressListener { progressMs, _ ->
        if (hasCurrentRemotePosition()) positionMs = progressMs.coerceAtLeast(0L)
    }

    fun start() {
        remote.registerCallback(statusCallback)
        if (initiallyPrepared) prepare()
    }

    private val initiallyPrepared = initial.prepared

    fun state(audioAttributes: AudioAttributes): SimpleBasePlayer.State {
        val commands = supportedCommands.buildUpon()
        if (seekable) commands.addAll(
            Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, Player.COMMAND_SEEK_BACK, Player.COMMAND_SEEK_FORWARD,
        )
        if (index > 0) commands.add(Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
        if (index > 0 || seekable) commands.add(Player.COMMAND_SEEK_TO_PREVIOUS)
        if (index + 1 < entries.size) commands.addAll(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, Player.COMMAND_SEEK_TO_NEXT)
        val state = SimpleBasePlayer.State.Builder()
            .setAvailableCommands(commands.build())
            .setAudioAttributes(audioAttributes)
            .setDeviceInfo(deviceInfo)
            .setPlaylist(entries.mapIndexed { itemIndex, entry ->
                SimpleBasePlayer.MediaItemData.Builder(entry.id)
                    .setMediaItem(entry.item)
                    .setDurationUs(if (itemIndex == index) Util.msToUs(durationMs) else C.TIME_UNSET)
                    .setIsSeekable(itemIndex == index && seekable)
                    .build()
            })
            .setCurrentMediaItemIndex(index)
            .setContentPositionMs(currentPosition())
            .setPlayWhenReady(playing, Player.PLAY_WHEN_READY_CHANGE_REASON_REMOTE)
            .setPlaybackState(playbackState)
        seekDiscontinuityMs?.let { state.setPositionDiscontinuity(Player.DISCONTINUITY_REASON_SEEK, it) }
        return state.build()
    }

    fun snapshot() = CastPlaybackSnapshot(
        entries.map(Entry::item), index, currentPosition(), isPrepared(), playing, playbackState == Player.STATE_ENDED,
    )

    fun setItems(items: List<MediaItem>, startIndex: Int, startPositionMs: Long) {
        val prepared = isPrepared()
        entries = items.map(::Entry)
        select(startIndex.coerceIn(0, entries.lastIndex.coerceAtLeast(0)), startPositionMs)
        syncReplacement(prepared)
    }

    fun addItems(at: Int, items: List<MediaItem>) {
        if (items.isEmpty()) return
        if (at != entries.size) {
            replaceItems(at, at, items)
            return
        }
        entries = entries + items.map(::Entry)
        appendMissing()
        changed()
    }

    fun replaceItems(from: Int, to: Int, items: List<MediaItem>) {
        editItems(from) {
            subList(from, to).clear()
            addAll(from, items.map(::Entry))
        }
    }

    fun moveItems(from: Int, to: Int, at: Int) {
        if (from == to || from == at) return
        editItems(at) {
            val moved = subList(from, to).toList()
            subList(from, to).clear()
            addAll(at, moved)
        }
    }

    private fun editItems(nearestIndex: Int, edit: MutableList<Entry>.() -> Unit) {
        val current = entries.getOrNull(index)
        val previousPosition = currentPosition()
        val prepared = isPrepared()
        entries = entries.toMutableList().apply(edit)
        val retainedIndex = entries.indexOf(current)
        if (retainedIndex >= 0) select(retainedIndex, previousPosition)
        else select(nearestIndex.coerceIn(0, entries.lastIndex.coerceAtLeast(0)), 0L)
        syncReplacement(prepared)
    }

    fun prepare() {
        if (entries.isNotEmpty() && playbackState == Player.STATE_IDLE) loadQueue()
    }

    fun setPlaying(value: Boolean) {
        playing = value
        if (!closed && loadedUntil != 0 && load == null && isPrepared()) sendPlayPause()
        changed()
    }

    fun seek(toIndex: Int, toPositionMs: Long) {
        if (toIndex !in entries.indices) return
        val targetPosition = toPositionMs.coerceAtLeast(0L)
        if (toIndex != index || load != null || playbackState == Player.STATE_ENDED) {
            val shouldLoad = isPrepared() || playbackState == Player.STATE_ENDED
            select(toIndex, targetPosition)
            if (shouldLoad) loadQueue()
        } else if (closed || loadedUntil == 0) {
            positionMs = targetPosition
        } else if (seekable) {
            val operation = Any()
            seekOperation = operation
            val request = MediaSeekOptions.Builder().setPosition(targetPosition).build()
            remote.seek(request).setResultCallback { result ->
                if (closed || seekOperation !== operation) return@setResultCallback
                seekOperation = null
                if (result.status.isSuccess) {
                    seekDiscontinuityMs = currentPosition()
                    changed()
                    seekDiscontinuityMs = null
                } else if (result.status.statusCode != CastStatusCodes.REPLACED) {
                    Log.w(TAG, "Cast seek failed (${result.status.statusCode})")
                }
            }
        }
        changed()
    }

    fun stop() {
        positionMs = currentPosition()
        val revision = requests.advance()
        load = null
        loadedUntil = 0
        appendPending = false
        transportOperation = null
        seekOperation = null
        playbackState = Player.STATE_IDLE
        seekable = false
        playing = false
        if (!closed && hasSentMedia) {
            hasSentMedia = false
            remote.stop().setResultCallback { result ->
                if (requests.accepts(revision) && !result.status.isSuccess && result.status.statusCode != CastStatusCodes.REPLACED) {
                    failed(this)
                }
            }
        }
        if (!closed) relay?.retain(emptyList())
        changed()
    }

    fun close() {
        if (closed) return
        positionMs = currentPosition()
        requests.close()
        load = null
        transportOperation = null
        seekOperation = null
        if (isPrepared()) playbackState = Player.STATE_BUFFERING
        remote.unregisterCallback(statusCallback)
        remote.removeProgressListener(progressListener)
        relay?.close()
    }

    fun ownsPlayback(): Boolean = hasSentMedia &&
        (load != null || remote.mediaStatus?.mediaInfo?.contentId == currentContentId())

    private fun syncReplacement(prepared: Boolean) {
        when {
            entries.isEmpty() -> stop()
            prepared -> loadQueue()
            else -> changed()
        }
    }

    private fun select(index: Int, positionMs: Long) {
        this.index = index
        this.positionMs = positionMs.coerceAtLeast(0L)
        durationMs = C.TIME_UNSET
        seekable = false
    }

    private fun isPrepared() = playbackState == Player.STATE_READY || playbackState == Player.STATE_BUFFERING

    private fun hasCurrentRemotePosition(): Boolean {
        if (closed || load != null || !isPrepared()) return false
        val status = remote.mediaStatus
        return status?.playerState in activeStates && status?.mediaInfo?.contentId == currentContentId()
    }

    private fun currentContentId() = entries.getOrNull(index)?.let { contentId(it, requests.generation) }

    private fun contentId(entry: Entry, revision: Long) = "$revision/${entry.id}"

    private fun currentPosition(): Long = if (hasCurrentRemotePosition()) {
        remote.approximateStreamPosition.coerceAtLeast(0L)
    } else positionMs

    private fun loadQueue() {
        playbackState = Player.STATE_BUFFERING
        if (closed) {
            changed()
            return
        }
        val entry = entries[index]
        val attempt = Load(index, minOf(index + RECEIVER_QUEUE_SIZE, entries.size), entry, positionMs)
        val revision = requests.advance()
        load = attempt
        loadedUntil = 0
        appendPending = false
        transportOperation = null
        seekOperation = null
        seekable = false
        handler.postDelayed({ if (!closed && load === attempt) failed(this) }, LOAD_TIMEOUT_MS)
        publish(entries.subList(attempt.from, attempt.until), revision) { items ->
            val queue = MediaQueueData.Builder()
                .setItems(items)
                .setStartIndex(0)
                .setStartTime(attempt.positionMs)
                .setRepeatMode(MediaStatus.REPEAT_MODE_REPEAT_OFF)
                .build()
            val request = MediaLoadRequestData.Builder()
                .setQueueData(queue)
                .setCurrentTime(attempt.positionMs)
                .setAutoplay(false)
                .build()
            remote.addProgressListener(progressListener, PROGRESS_INTERVAL_MS)
            hasSentMedia = true
            remote.load(request).setResultCallback { result ->
                if (closed || load !== attempt) return@setResultCallback
                if (result.status.isSuccess) {
                    attempt.acknowledged = true
                    updateStatus()
                } else {
                    Log.w(TAG, "Cast load failed (${result.status.statusCode})")
                    failed(this)
                }
            }
        }
        changed()
    }

    private fun appendMissing() {
        val endingIndex = minOf(loadedFrom + RECEIVER_QUEUE_SIZE, entries.size)
        if (closed || load != null || appendPending || loadedUntil == 0 || loadedUntil >= endingIndex) return
        val revision = requests.generation
        appendPending = true
        publish(entries.subList(loadedUntil, endingIndex), revision) { items ->
            remote.queueInsertItems(items.toTypedArray(), MediaQueueItem.INVALID_ITEM_ID, null)
                .setResultCallback { result ->
                    if (!requests.accepts(revision)) return@setResultCallback
                    if (result.status.isSuccess) {
                        loadedUntil = endingIndex
                        appendPending = false
                        updateStatus()
                        appendMissing()
                    } else {
                        Log.w(TAG, "Cast queue insert failed (${result.status.statusCode})")
                        failed(this)
                    }
                }
        }
    }

    private fun publish(requested: List<Entry>, revision: Long, onPublished: (List<MediaQueueItem>) -> Unit) {
        val selected = requested.toList()
        worker.execute {
            if (!requests.accepts(revision)) return@execute
            val published = runCatching {
                val endpoint = relay ?: CastMediaRelay(
                    context, receiverAddress ?: throw IOException("Cast receiver has no network address"),
                ).also { relay = it }
                if (closed) {
                    endpoint.close()
                    return@execute
                }
                selected.zip(endpoint.publish(selected.map(Entry::item))) { entry, publication ->
                    toCastItem(entry, publication, revision)
                }
            }
            handler.post {
                if (requests.accepts(revision)) published.fold(onPublished) { failed(this) }
            }
        }
    }

    private fun updateStatus() {
        if (closed) return
        val status = remote.mediaStatus ?: return
        val key = status.mediaInfo?.contentId
        val generation = requests.generation
        val pending = load
        if (pending != null) {
            val loadedPosition = remote.approximateStreamPosition.coerceAtLeast(0L)
            when (castLoadOutcome(
                pending.acknowledged, key == contentId(pending.entry, generation), status.playerState, status.idleReason,
                pending.positionMs, loadedPosition,
            )) {
                CastLoadOutcome.WAITING -> return
                CastLoadOutcome.FAILED -> {
                    failed(this)
                    return
                }
                CastLoadOutcome.READY -> Unit
            }
            loadedFrom = pending.from
            loadedUntil = pending.until
            load = null
            playbackState = Player.STATE_READY
            positionMs = loadedPosition
            updateMetadata(status)
            relay?.retain(entries.subList(loadedFrom, loadedUntil).map(Entry::item))
            if (playing) sendPlayPause()
            appendMissing()
            changed()
            return
        }

        if (loadedUntil == 0 || (key != null && !key.startsWith("$generation/"))) return
        if (status.playerState == MediaStatus.PLAYER_STATE_IDLE) {
            when (status.idleReason) {
                MediaStatus.IDLE_REASON_ERROR -> failed(this)
                MediaStatus.IDLE_REASON_CANCELED -> if (session.isConnected) stopFromReceiver(Player.STATE_IDLE)
                MediaStatus.IDLE_REASON_FINISHED -> finishWindow()
            }
            return
        }
        val statusIndex = (loadedFrom until loadedUntil).firstOrNull { contentId(entries[it], generation) == key }
        if (statusIndex == null || status.playerState !in activeStates) return
        index = statusIndex
        positionMs = remote.approximateStreamPosition.coerceAtLeast(0L)
        playbackState = when (status.playerState) {
            MediaStatus.PLAYER_STATE_PAUSED, MediaStatus.PLAYER_STATE_PLAYING -> Player.STATE_READY
            else -> Player.STATE_BUFFERING
        }
        if (transportOperation == null && playbackState == Player.STATE_READY) {
            playing = status.playerState == MediaStatus.PLAYER_STATE_PLAYING
        }
        updateMetadata(status)
        changed()
    }

    private fun finishWindow() {
        if (index + 1 != loadedUntil) return
        if (index == entries.lastIndex) {
            stopFromReceiver(Player.STATE_ENDED)
        } else {
            select(index + 1, 0L)
            loadQueue()
        }
    }

    private fun stopFromReceiver(newState: Int) {
        requests.advance()
        loadedUntil = 0
        appendPending = false
        transportOperation = null
        seekOperation = null
        hasSentMedia = false
        playing = false
        playbackState = newState
        seekable = false
        if (newState == Player.STATE_ENDED && durationMs > 0L) positionMs = durationMs
        relay?.retain(emptyList())
        changed()
    }

    private fun updateMetadata(status: MediaStatus) {
        durationMs = remote.streamDuration.takeIf { it > 0 } ?: C.TIME_UNSET
        seekable = status.isMediaCommandSupported(MediaStatus.COMMAND_SEEK)
    }

    private fun sendPlayPause() {
        val operation = Any()
        transportOperation = operation
        val request = if (playing) remote.play() else remote.pause()
        request.setResultCallback { result ->
            if (closed || transportOperation !== operation) return@setResultCallback
            transportOperation = null
            if (result.status.isSuccess || result.status.statusCode == CastStatusCodes.REPLACED) updateStatus()
            else failed(this)
        }
    }

    private fun toCastItem(entry: Entry, publication: CastMediaPublication, revision: Long): MediaQueueItem {
        val metadata = MediaMetadata(MediaMetadata.MEDIA_TYPE_MUSIC_TRACK)
        entry.item.mediaMetadata.title?.let { metadata.putString(MediaMetadata.KEY_TITLE, it.take(160).toString()) }
        entry.item.mediaMetadata.artist?.let { metadata.putString(MediaMetadata.KEY_ARTIST, it.take(160).toString()) }
        entry.item.mediaMetadata.albumTitle?.let { metadata.putString(MediaMetadata.KEY_ALBUM_TITLE, it.take(160).toString()) }
        val media = MediaInfo.Builder(contentId(entry, revision))
            .setContentUrl(publication.url)
            .setContentType(publication.contentType)
            .setStreamType(MediaInfo.STREAM_TYPE_BUFFERED)
            .setMetadata(metadata)
            .build()
        return MediaQueueItem.Builder(media).setAutoplay(true).build()
    }

    private companion object {
        const val TAG = "MediadekaCast"
        const val LOAD_TIMEOUT_MS = 15_000L
        const val PROGRESS_INTERVAL_MS = 1_000L
        const val RECEIVER_QUEUE_SIZE = 12
        val activeStates = setOf(
            MediaStatus.PLAYER_STATE_PLAYING, MediaStatus.PLAYER_STATE_PAUSED,
            MediaStatus.PLAYER_STATE_BUFFERING, MediaStatus.PLAYER_STATE_LOADING,
        )
        val deviceInfo = DeviceInfo.Builder(DeviceInfo.PLAYBACK_TYPE_REMOTE).build()
        val supportedCommands = Player.Commands.Builder().addAll(
            Player.COMMAND_PLAY_PAUSE, Player.COMMAND_PREPARE, Player.COMMAND_STOP,
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_TIMELINE, Player.COMMAND_GET_METADATA,
            Player.COMMAND_GET_AUDIO_ATTRIBUTES, Player.COMMAND_SET_MEDIA_ITEM, Player.COMMAND_CHANGE_MEDIA_ITEMS,
            Player.COMMAND_SEEK_TO_DEFAULT_POSITION, Player.COMMAND_SEEK_TO_MEDIA_ITEM, Player.COMMAND_RELEASE,
        ).build()
    }
}
