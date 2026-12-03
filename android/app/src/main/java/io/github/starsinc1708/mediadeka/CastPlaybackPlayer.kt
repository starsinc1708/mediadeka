package io.github.starsinc1708.mediadeka

import android.content.Context
import android.os.Handler
import android.util.Log
import android.widget.Toast
import androidx.annotation.OptIn
import androidx.media3.common.ForwardingSimpleBasePlayer
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import com.google.android.gms.cast.framework.CastContext
import com.google.android.gms.cast.framework.CastReasonCodes
import com.google.android.gms.cast.framework.CastSession
import com.google.android.gms.cast.framework.SessionManager
import com.google.android.gms.cast.framework.SessionManagerListener
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import java.util.concurrent.Executors

@OptIn(UnstableApi::class)
internal class CastPlaybackPlayer(
    private val context: Context,
    private val local: Player,
) : ForwardingSimpleBasePlayer(local) {
    private val handler = Handler(local.applicationLooper)
    private val worker = Executors.newSingleThreadExecutor()
    private var castContext: CastContext? = null
    private val manager: SessionManager? get() = castContext?.sessionManager
    private var route: CastPlaybackRoute? = null
    private var released = false
    private val sessionListener = object : SessionManagerListener<CastSession> {
        override fun onSessionStarting(session: CastSession) = Unit

        override fun onSessionStarted(session: CastSession, sessionId: String) {
            Log.i(TAG, "Cast session started")
            attach(session)
        }

        override fun onSessionStartFailed(session: CastSession, error: Int) {
            connectionFailed("start", error)
        }

        override fun onSessionEnding(session: CastSession) {
            Log.i(TAG, "Cast session ending")
            routeFor(session)?.let(::detach)
        }

        override fun onSessionEnded(session: CastSession, error: Int) {
            Log.i(TAG, "Cast session ended ($error)")
            routeFor(session)?.let(::restoreLocal)
        }

        override fun onSessionResuming(session: CastSession, sessionId: String) = Unit

        override fun onSessionResumed(session: CastSession, wasSuspended: Boolean) {
            Log.i(TAG, "Cast session resumed")
            attach(session)
        }

        override fun onSessionResumeFailed(session: CastSession, error: Int) {
            connectionFailed("resume", error)
            routeFor(session)?.let(::restoreLocal)
        }

        override fun onSessionSuspended(session: CastSession, reason: Int) {
            Log.w(TAG, "Cast session suspended ($reason)")
            routeFor(session)?.let(::failRoute)
        }
    }

    init {
        CastContext.getSharedInstance(context, worker).addOnSuccessListener { cast ->
            if (!released) {
                castContext = cast
                val sessions = cast.sessionManager
                sessions.addSessionManagerListener(sessionListener, CastSession::class.java)
                sessions.currentCastSession?.takeIf { it.isConnected }?.let(::attach)
            }
        }.addOnFailureListener {
            Log.i(TAG, "Cast SDK unavailable")
        }
    }

    override fun getState(): State = route?.state(local.audioAttributes) ?: super.getState()

    override fun handleSetMediaItems(items: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long): ListenableFuture<*> {
        val cast = route ?: return super.handleSetMediaItems(items, startIndex, startPositionMs)
        cast.setItems(items, startIndex, startPositionMs)
        return Futures.immediateVoidFuture()
    }

    override fun handleAddMediaItems(index: Int, items: MutableList<MediaItem>): ListenableFuture<*> {
        val cast = route ?: return super.handleAddMediaItems(index, items)
        cast.addItems(index, items)
        return Futures.immediateVoidFuture()
    }

    override fun handleMoveMediaItems(fromIndex: Int, toIndex: Int, newIndex: Int): ListenableFuture<*> {
        val cast = route ?: return super.handleMoveMediaItems(fromIndex, toIndex, newIndex)
        cast.moveItems(fromIndex, toIndex, newIndex)
        return Futures.immediateVoidFuture()
    }

    override fun handleReplaceMediaItems(fromIndex: Int, toIndex: Int, items: MutableList<MediaItem>): ListenableFuture<*> {
        val cast = route ?: return super.handleReplaceMediaItems(fromIndex, toIndex, items)
        cast.replaceItems(fromIndex, toIndex, items)
        return Futures.immediateVoidFuture()
    }

    override fun handleRemoveMediaItems(fromIndex: Int, toIndex: Int): ListenableFuture<*> {
        val cast = route ?: return super.handleRemoveMediaItems(fromIndex, toIndex)
        cast.replaceItems(fromIndex, toIndex, emptyList())
        return Futures.immediateVoidFuture()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        val cast = route ?: return super.handleSetPlayWhenReady(playWhenReady)
        cast.setPlaying(playWhenReady)
        return Futures.immediateVoidFuture()
    }

    override fun handlePrepare(): ListenableFuture<*> {
        val cast = route ?: return super.handlePrepare()
        cast.prepare()
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        val cast = route ?: return super.handleSeek(mediaItemIndex, positionMs, seekCommand)
        cast.seek(mediaItemIndex, positionMs)
        return Futures.immediateVoidFuture()
    }

    override fun handleStop(): ListenableFuture<*> {
        val cast = route ?: return super.handleStop()
        cast.stop()
        return Futures.immediateVoidFuture()
    }

    override fun handleRelease(): ListenableFuture<*> {
        released = true
        manager?.removeSessionManagerListener(sessionListener, CastSession::class.java)
        route?.let { cast ->
            val stopReceiver = cast.ownsPlayback()
            cast.close()
            if (stopReceiver && manager?.currentCastSession === cast.session) manager?.endCurrentSession(true)
        }
        route = null
        castContext = null
        worker.shutdown()
        handler.removeCallbacksAndMessages(null)
        return super.handleRelease()
    }

    private fun attach(session: CastSession) {
        if (released || routeFor(session) != null) return
        val remote = session.remoteMediaClient
        if (remote == null) {
            Toast.makeText(context, R.string.cast_playback_failed, Toast.LENGTH_SHORT).show()
            manager?.endCurrentSession(false)
            return
        }
        val initial = route?.let { previous ->
            previous.close()
            previous.snapshot()
        } ?: snapshotLocal()
        val cast = CastPlaybackRoute(
            context, session, remote, handler, worker, initial, ::invalidateState, ::failRoute,
        )
        route = cast
        local.pause()
        local.stop()
        cast.start()
        invalidateState()
    }

    private fun routeFor(session: CastSession) = route?.takeIf { it.session === session }

    private fun connectionFailed(stage: String, status: Int) {
        val reason = castContext?.getCastReasonCodeForCastStatusCode(status) ?: CastReasonCodes.UNKNOWN_REASON
        Log.w(TAG, "Cast session $stage failed (status=$status, reason=$reason)")
        if (reason != CastReasonCodes.CAST_CANCELLED) {
            Toast.makeText(context, R.string.cast_connection_failed, Toast.LENGTH_SHORT).show()
        }
    }

    private fun snapshotLocal() = CastPlaybackSnapshot(
        items = List(local.mediaItemCount, local::getMediaItemAt),
        index = local.currentMediaItemIndex,
        positionMs = local.contentPosition.coerceAtLeast(0L),
        prepared = local.playbackState != Player.STATE_IDLE && local.playbackState != Player.STATE_ENDED,
        playing = local.playWhenReady && local.playbackState != Player.STATE_ENDED,
        ended = local.playbackState == Player.STATE_ENDED,
    )

    private fun failRoute(cast: CastPlaybackRoute) {
        if (route !== cast || cast.closed) return
        Log.w(TAG, "Cast playback failed, restoring local playback")
        Toast.makeText(context, R.string.cast_playback_failed, Toast.LENGTH_SHORT).show()
        val stopReceiver = cast.ownsPlayback()
        if (manager?.currentCastSession === cast.session) {
            detach(cast)
            manager?.endCurrentSession(stopReceiver)
        } else {
            restoreLocal(cast)
        }
    }

    private fun detach(cast: CastPlaybackRoute) {
        if (cast.closed) return
        cast.close()
        invalidateState()
        handler.postDelayed({ restoreLocal(cast) }, SESSION_END_TIMEOUT_MS)
    }

    private fun restoreLocal(cast: CastPlaybackRoute) {
        if (route !== cast || released) return
        cast.close()
        val previous = cast.snapshot()
        local.setMediaItems(previous.items, previous.index, previous.phonePositionMs)
        if (previous.prepared && previous.items.isNotEmpty()) local.prepare()
        local.playWhenReady = previous.playing
        route = null
        invalidateState()
    }

    private companion object {
        const val TAG = "MediadekaCast"
        const val SESSION_END_TIMEOUT_MS = 2_000L
    }
}
