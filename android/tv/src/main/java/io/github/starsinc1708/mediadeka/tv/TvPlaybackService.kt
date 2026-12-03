package io.github.starsinc1708.mediadeka.tv

import android.app.PendingIntent
import android.content.Intent
import android.os.Process
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSourceException
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import androidx.media3.session.SessionCommands
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

@OptIn(UnstableApi::class)
class TvPlaybackService : MediaSessionService() {
    private lateinit var accounts: TvAccounts
    private var accountListener: ((TvAccountState) -> Unit)? = null
    private var mediaSession: MediaSession? = null

    override fun onCreate() {
        super.onCreate()
        accounts = TvAccounts.get(this)
        val audio = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()
        val sources = DataSource.Factory {
            val session = accounts.state.session
                ?: throw DataSourceException(PlaybackException.ERROR_CODE_IO_NO_PERMISSION)
            val client = accounts.client.streamingHttpClient(session) { accounts.expire(session) }
            OkHttpDataSource.Factory(client).createDataSource()
        }
        val player = ExoPlayer.Builder(this)
            .setAudioAttributes(audio, true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_LOCAL)
            .setMediaSourceFactory(DefaultMediaSourceFactory(this).setDataSourceFactory(sources))
            .build()
        var boundAccount = accounts.state.session
        val onAccount: (TvAccountState) -> Unit = { account ->
            val previous = boundAccount
            boundAccount = account.session
            if (previous != null && previous !== boundAccount) {
                player.stop()
                player.clearMediaItems()
            }
        }
        accountListener = onAccount
        accounts.observe(onAccount)
        val launchIntent = Intent(this, TvActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val launch = PendingIntent.getActivity(
            this, 0, launchIntent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        mediaSession = MediaSession.Builder(this, player)
            .setSessionActivity(launch)
            .setCallback(TvSessionCallback())
            .build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = mediaSession

    override fun onDestroy() {
        accountListener?.let(accounts::remove)
        accountListener = null
        mediaSession?.let {
            it.player.release()
            it.release()
        }
        mediaSession = null
        super.onDestroy()
    }

    private fun isAppController(session: MediaSession, controller: MediaSession.ControllerInfo): Boolean =
        controller.uid == Process.myUid() &&
            controller.packageName == packageName &&
            !session.isMediaNotificationController(controller)

    private inner class TvSessionCallback : MediaSession.Callback {
        override fun onConnect(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): MediaSession.ConnectionResult {
            val notification = session.isMediaNotificationController(controller)
            if (notification && controller.uid != Process.myUid()) {
                return MediaSession.ConnectionResult.reject()
            }
            if (isAppController(session, controller)) return super.onConnect(session, controller)
            if (!notification && !controller.isTrusted) return MediaSession.ConnectionResult.reject()
            return MediaSession.ConnectionResult.accept(SessionCommands.EMPTY, transportCommands)
        }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: List<MediaItem>,
        ): ListenableFuture<List<MediaItem>> {
            val session = accounts.state.session
            val allowed = isAppController(mediaSession, controller) && session != null &&
                mediaItems.all { item ->
                    item.localConfiguration?.uri?.let { accounts.client.isStreamUri(session, it) } == true
                }
            return if (allowed) Futures.immediateFuture(mediaItems) else {
                Futures.immediateFailedFuture(SecurityException("Invalid Jellyfin media items"))
            }
        }
    }

    private companion object {
        val transportCommands = Player.Commands.Builder()
            .addAll(
                Player.COMMAND_PLAY_PAUSE,
                Player.COMMAND_PREPARE,
                Player.COMMAND_STOP,
                Player.COMMAND_SEEK_TO_DEFAULT_POSITION,
                Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_PREVIOUS,
                Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
                Player.COMMAND_SEEK_TO_NEXT,
                Player.COMMAND_SEEK_TO_MEDIA_ITEM,
                Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
                Player.COMMAND_GET_TIMELINE,
                Player.COMMAND_GET_METADATA,
                Player.COMMAND_GET_AUDIO_ATTRIBUTES,
            )
            .build()
    }
}
