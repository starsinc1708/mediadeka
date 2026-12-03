package io.github.starsinc1708.mediadeka.tv

import android.app.Activity
import android.content.ComponentName
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.Future

@OptIn(UnstableApi::class)
class TvActivity : Activity() {
    private val catalog = Executors.newFixedThreadPool(2)
    private val handler = Handler(Looper.getMainLooper())
    private val main = Executor { handler.post(it) }

    private lateinit var accounts: TvAccounts
    private var displayedSession: JellyfinSession? = null
    private lateinit var ui: TvUi
    private var state = TvUiState()
    private var visible = false
    private var platformBack: OnBackInvokedCallback? = null
    private var connection: ListenableFuture<MediaController>? = null
    private var player: MediaController? = null
    private var playbackError: String? = null
    private var query = ""

    private val libraryRequest = CatalogRequest()
    private val searchRequest = CatalogRequest()
    private val accountListener: (TvAccountState) -> Unit = ::showAccount

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            if (player === this@TvActivity.player) refreshPlayback()
        }

        override fun onPlayerError(error: PlaybackException) {
            playbackError = getString(R.string.tv_playback_failed)
            refreshPlayback()
        }
    }

    private val progress = object : Runnable {
        override fun run() {
            if (!visible) return
            val controller = player
            if (controller != null && controller.isPlaying) {
                val position = controller.currentPosition.coerceAtLeast(0)
                update(state.copy(playback = state.playback.copy(positionMs = position)))
            }
            handler.postDelayed(this, 500)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        accounts = TvAccounts.get(this)
        ui = TvUi(this, ::dispatch)
        ui.restoreState(savedInstanceState)
        setContentView(ui.view)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            val callback = OnBackInvokedCallback { if (!ui.onBack()) finish() }
            onBackInvokedDispatcher.registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback,
            )
            platformBack = callback
        }

        accounts.observe(accountListener)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        ui.saveState(outState)
        super.onSaveInstanceState(outState)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU && keyCode == KeyEvent.KEYCODE_BACK &&
            event.isTracking && !event.isCanceled && ui.onBack()
        ) return true
        return super.onKeyUp(keyCode, event)
    }

    override fun onStart() {
        super.onStart()
        visible = true
        connectPlayer()
        handler.post(progress)
    }

    override fun onStop() {
        visible = false
        handler.removeCallbacks(progress)
        player?.removeListener(listener)
        player = null
        connection?.let(MediaController::releaseFuture)
        connection = null
        super.onStop()
    }

    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            platformBack?.let(onBackInvokedDispatcher::unregisterOnBackInvokedCallback)
        }
        libraryRequest.reset()
        searchRequest.reset()
        catalog.shutdownNow()
        accounts.remove(accountListener)
        super.onDestroy()
    }

    private fun connectPlayer() {
        if (!visible || connection != null) return
        val token = SessionToken(this, ComponentName(this, TvPlaybackService::class.java))
        val future = MediaController.Builder(this, token).buildAsync()
        connection = future
        future.addListener({
            if (connection !== future || !visible) return@addListener
            player = runCatching { future.get() }.getOrNull()
            player?.addListener(listener)
            playbackError = if (player == null) getString(R.string.tv_player_connection_failed) else null
            refreshPlayback()
        }, main)
    }

    private fun dispatch(action: TvAction) {
        when (action) {
            is TvAction.Connect -> accounts.connect(action.server, action.user, action.password)
            TvAction.Disconnect -> {
                accounts.state.session?.let { accounts.disconnect(it) }
            }
            TvAction.ReloadLibrary -> loadCatalog(searching = false, append = false)
            TvAction.LoadNextLibrary -> loadCatalog(searching = false, append = true)
            is TvAction.Search -> search(action.query)
            TvAction.LoadNextSearch -> loadCatalog(searching = true, append = true)
            is TvAction.Add -> control { controller, session ->
                controller.addMediaItem(mediaItem(session, action.track))
            }
            is TvAction.Play -> control { controller, session ->
                if (action.index in action.visible.indices) {
                    controller.setMediaItems(
                        action.visible.map { mediaItem(session, it) }, action.index, C.TIME_UNSET,
                    )
                    controller.prepare()
                    controller.play()
                }
            }
            is TvAction.PlayQueue -> control { controller, _ ->
                if (action.index in 0 until controller.mediaItemCount) {
                    controller.seekToDefaultPosition(action.index)
                    start(controller)
                }
            }
            TvAction.TogglePlayPause -> control { controller, _ ->
                if (controller.playWhenReady && controller.playbackState != Player.STATE_ENDED) {
                    controller.pause()
                } else {
                    if (controller.playbackState == Player.STATE_ENDED) {
                        controller.seekToDefaultPosition()
                    }
                    start(controller)
                }
            }
            TvAction.Previous -> control { controller, _ ->
                if (controller.hasPreviousMediaItem()) controller.seekToPreviousMediaItem()
            }
            TvAction.Next -> control { controller, _ ->
                if (controller.hasNextMediaItem()) controller.seekToNextMediaItem()
            }
            is TvAction.SeekBy -> control { controller, _ ->
                if (controller.isCurrentMediaItemSeekable) {
                    val end = duration(controller.duration) ?: Long.MAX_VALUE
                    val position = (controller.currentPosition + action.ms).coerceIn(0, end)
                    controller.seekTo(position)
                }
            }
        }
    }

    private fun showAccount(account: TvAccountState) {
        val session = account.session
        val switched = displayedSession !== session
        if (switched) {
            displayedSession = session
            query = ""
            playbackError = null
            libraryRequest.reset()
            searchRequest.reset()
        }
        val visibleState = if (switched) TvUiState() else state
        update(visibleState.copy(
            connectedServer = session?.serverUrl,
            connectedUser = session?.userName,
            connecting = account.connecting,
            connectionError = account.error,
        ))
        refreshPlayback()
        if (switched && session != null) loadCatalog(searching = false, append = false)
    }

    private fun search(input: String) {
        query = input.trim().take(256)
        if (query.isEmpty()) {
            searchRequest.reset()
            update(state.copy(search = TvCatalogState()))
        } else {
            loadCatalog(searching = true, append = false)
        }
    }

    private fun loadCatalog(searching: Boolean, append: Boolean) {
        val session = accounts.state.session ?: return
        val request = if (searching) searchRequest else libraryRequest
        val current = if (searching) state.search else state.library
        if (append && (current.loading || !current.hasMore)) return
        request.job?.cancel(true)
        val generation = ++request.generation
        val offset = if (append) request.nextIndex else 0
        val previous = if (append) current.tracks else emptyList()
        val searchTerm = query
        setCatalog(searching, if (append) current.copy(loading = true, error = null) else {
            TvCatalogState(loading = true)
        })
        request.job = catalog.submit {
            val result = runCatching {
                if (searching) accounts.client.search(session, searchTerm, offset, PAGE_SIZE)
                else accounts.client.library(session, offset, PAGE_SIZE)
            }
            deliver {
                if (request.generation != generation || accounts.state.session !== session) return@deliver
                request.job = null
                result.fold({ page ->
                    request.nextIndex = offset + page.consumed
                    setCatalog(searching, TvCatalogState(
                        tracks = (previous + page.tracks).distinctBy(JellyfinTrack::id),
                        hasMore = page.hasMore,
                    ))
                }, { error ->
                    if ((error as? JellyfinException)?.sessionExpired == true) {
                        accounts.disconnect(session, message(error, R.string.tv_catalog_failed))
                    } else {
                        setCatalog(searching, TvCatalogState(
                            tracks = previous,
                            error = message(error, R.string.tv_catalog_failed),
                            hasMore = append,
                        ))
                    }
                })
            }
        }
    }

    private fun setCatalog(searching: Boolean, value: TvCatalogState) {
        update(if (searching) state.copy(search = value) else state.copy(library = value))
    }

    private fun control(action: (MediaController, JellyfinSession) -> Unit) {
        val controller = player ?: return
        val session = accounts.state.session ?: return
        playbackError = null
        runCatching { action(controller, session) }.onFailure {
            playbackError = getString(R.string.tv_playback_failed)
        }
        refreshPlayback()
    }

    private fun start(controller: MediaController) {
        if (controller.mediaItemCount == 0) return
        if (controller.playbackState == Player.STATE_IDLE) controller.prepare()
        controller.play()
    }

    private fun mediaItem(session: JellyfinSession, track: JellyfinTrack): MediaItem =
        MediaItem.Builder()
            .setMediaId(track.id)
            .setUri(accounts.client.streamUri(session, track))
            .setMediaMetadata(MediaMetadata.Builder()
                .setTitle(track.title)
                .setArtist(track.artist)
                .setAlbumTitle(track.album)
                .setDurationMs(track.durationMs)
                .build())
            .build()

    private fun refreshPlayback() {
        val controller = player
        if (controller == null || accounts.state.session == null) {
            update(state.copy(playback = TvPlaybackState(error = playbackError)))
            return
        }
        val queue = List(controller.mediaItemCount) { index ->
            val item = controller.getMediaItemAt(index)
            val properties = item.mediaMetadata
            JellyfinTrack(
                item.mediaId, properties.title?.toString().orEmpty(), properties.artist?.toString().orEmpty(),
                properties.albumTitle?.toString().orEmpty(), properties.durationMs,
            )
        }
        val index = controller.currentMediaItemIndex.takeIf { it in queue.indices } ?: -1
        val phase = controller.playbackState
        update(state.copy(playback = TvPlaybackState(
            queue = queue,
            currentIndex = index,
            positionMs = controller.currentPosition.coerceAtLeast(0),
            durationMs = duration(controller.duration) ?: queue.getOrNull(index)?.durationMs,
            playing = controller.playWhenReady && phase != Player.STATE_ENDED,
            ready = true,
            buffering = phase == Player.STATE_BUFFERING,
            canPrevious = controller.hasPreviousMediaItem(),
            canNext = controller.hasNextMediaItem(),
            canSeek = controller.isCurrentMediaItemSeekable,
            error = playbackError,
        )))
    }

    private fun update(next: TvUiState) {
        state = next
        ui.render(next)
    }

    private fun deliver(action: () -> Unit) {
        handler.post { if (!isDestroyed) action() }
    }

    private fun message(error: Throwable, fallback: Int): String =
        (error as? JellyfinException)?.message ?: getString(fallback)

    private class CatalogRequest {
        var generation = 0
        var nextIndex = 0
        var job: Future<*>? = null

        fun reset() {
            generation++
            nextIndex = 0
            job?.cancel(true)
            job = null
        }
    }

    private companion object {
        const val PAGE_SIZE = 100

        fun duration(milliseconds: Long): Long? = milliseconds.takeIf { it > 0 }
    }
}
