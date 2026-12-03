package io.github.starsinc1708.mediadeka

import android.content.Context
import android.content.res.ColorStateList
import android.net.Uri
import android.text.TextUtils
import android.text.format.DateUtils
import android.view.Gravity
import android.view.View
import android.widget.ImageButton
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import kotlin.math.roundToInt

internal data class PlaybackUiState(
    val title: CharSequence,
    val artist: String,
    val uri: Uri?,
    val hasTrack: Boolean,
    val status: String,
    val retry: Boolean,
    val canPlay: Boolean,
    val canPrevious: Boolean,
    val canNext: Boolean,
    val paused: Boolean,
)

internal class PlaybackPanels(
    private val context: Context,
    private val artwork: LocalArtwork,
    castButton: View,
    open: () -> Unit,
    close: () -> Unit,
    queue: () -> Unit,
    lyrics: () -> Unit,
    retry: () -> Unit,
    toggle: () -> Unit,
    previous: () -> Unit,
    next: () -> Unit,
    beginSeek: () -> Unit,
    seekTo: (progress: Int, tracking: Boolean) -> Unit,
    finishSeek: (progress: Int) -> Unit,
) {
    private val title = context.text(30f, bold = true)
    private val artist = context.text(17f, MUTED)
    private val status = context.text(14f, MUTED).apply {
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
    }
    private val retryButton = context.action(R.string.retry, secondary = true, handler = retry)
    private val cover = context.cover(20, 72)
    private val miniCover = context.cover(8, 24)
    private val miniOpen = context.row()
    private val lyricsCover = context.cover(10, 28)
    private val miniTitle = context.text(15f, bold = true).singleLine()
    private val miniArtist = context.text(13f, MUTED).singleLine()
    private val lyricsTitle = context.text(19f, bold = true)
    private val lyricsArtist = context.text(15f, MUTED)
    private val miniPlay = context.iconButton(Glyph.Play, R.string.play, action = toggle)
    private val play = context.iconButton(Glyph.Play, R.string.play, edge = 68, filled = true, action = toggle)
    private val previousButton = context.iconButton(Glyph.Previous, R.string.previous, action = previous)
    private val nextButton = context.iconButton(Glyph.Next, R.string.next, action = next)
    private val lyricButton = context.action(R.string.lyrics, handler = lyrics)
    private val queueButton = context.action(R.string.queue, handler = queue)
    private val played = context.text(13f, MUTED)
    private val length = context.text(13f, MUTED)
    private val miniPosition = ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply {
        max = SEEK_STEPS
        progressTintList = ColorStateList.valueOf(COPPER)
        progressBackgroundTintList = ColorStateList.valueOf(RULE)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }
    private var coverUri: Uri? = null
    private var tracking = false
    private val seek = SeekBar(context).apply {
        max = SEEK_STEPS
        minimumHeight = context.dp(48)
        background = context.ghostBackground(8)
        paddingForTrack()
        contentDescription = context.getString(R.string.seek_label)
        progressTintList = controlTint(COPPER)
        progressBackgroundTintList = ColorStateList.valueOf(RULE)
        thumbTintList = controlTint(INK)
        setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onStartTrackingTouch(bar: SeekBar) {
                tracking = true
                beginSeek()
            }

            override fun onStopTrackingTouch(bar: SeekBar) {
                tracking = false
                finishSeek(bar.progress)
            }

            override fun onProgressChanged(bar: SeekBar, progress: Int, fromUser: Boolean) {
                if (fromUser) seekTo(progress, tracking)
            }
        })
    }

    val lyricsHeader: View = context.row().apply {
        setPadding(context.dp(20), context.dp(12), context.dp(20), context.dp(10))
        addView(lyricsCover, LinearLayout.LayoutParams(context.dp(62), context.dp(62)))
        addView(context.column().apply {
            setPadding(context.dp(12), 0, 0, 0)
            addView(lyricsTitle)
            addView(lyricsArtist)
        }, LinearLayout.LayoutParams(0, -2, 1f))
    }

    val lyricsControls = context.column().apply {
        setPadding(context.dp(22), 0, context.dp(22), context.dp(10))
    }

    private val fullControls = context.column()
    private val controls = context.column().apply {
        addView(seek, LinearLayout.LayoutParams(-1, context.dp(48)).apply {
            topMargin = context.dp(10)
        })
        addView(context.row().apply {
            addView(played, LinearLayout.LayoutParams(0, -2, 1f))
            addView(length)
        })
        addView(context.row().apply {
            gravity = Gravity.CENTER
            addView(previousButton, LinearLayout.LayoutParams(context.dp(54), context.dp(54)))
            addView(play, LinearLayout.LayoutParams(context.dp(68), context.dp(68)).apply {
                marginStart = context.dp(18)
                marginEnd = context.dp(18)
            })
            addView(nextButton, LinearLayout.LayoutParams(context.dp(54), context.dp(54)))
        }, LinearLayout.LayoutParams(-1, -2).apply { topMargin = context.dp(16) })
    }

    val mini: View = context.column().apply {
        background = context.surface(0xe82f2931.toInt(), 18, RULE)
        setPadding(context.dp(8), context.dp(5), context.dp(6), context.dp(5))
        val progress = miniPosition
        addView(context.row().apply {
            addView(miniOpen.apply {
                background = context.ghostBackground()
                isFocusable = true
                setOnClickListener { open() }
                addView(miniCover, LinearLayout.LayoutParams(context.dp(46), context.dp(46)))
                addView(context.column().apply {
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                    setPadding(context.dp(10), 0, context.dp(4), 0)
                    addView(miniTitle)
                    addView(miniArtist)
                }, LinearLayout.LayoutParams(0, -2, 1f))
            }, LinearLayout.LayoutParams(0, -2, 1f))
            addView(miniPlay, LinearLayout.LayoutParams(context.dp(48), context.dp(48)))
        })
        addView(progress, LinearLayout.LayoutParams(-1, context.dp(3)).apply {
            marginStart = context.dp(3)
            marginEnd = context.dp(5)
            topMargin = context.dp(4)
        })
    }

    val full: View = context.column().apply {
        addView(context.row().apply {
            addView(context.iconButton(Glyph.Down, R.string.collapse_player, action = close),
                LinearLayout.LayoutParams(context.dp(48), context.dp(48)))
            addView(context.text(17f, bold = true).apply {
                setText(R.string.now_playing)
                gravity = Gravity.CENTER
            }, LinearLayout.LayoutParams(0, -2, 1f))
            addView(castButton, LinearLayout.LayoutParams(context.dp(48), context.dp(48)))
        })
        val content = context.column().apply {
            val inset = context.dp(22)
            setPadding(inset, context.dp(12), inset, context.dp(12))
            addView(cover, LinearLayout.LayoutParams(context.dp(280), context.dp(280)).apply {
                gravity = Gravity.CENTER_HORIZONTAL
                bottomMargin = context.dp(24)
            })
            addOnLayoutChangeListener { _, left, _, right, _, _, _, _, _ ->
                val edge = (right - left - 2 * inset).coerceIn(1, context.dp(480))
                val params = cover.layoutParams
                if (params.width != edge) {
                    params.width = edge
                    params.height = edge
                    cover.layoutParams = params
                }
            }
            addView(title)
            addView(artist)
            addView(status)
            addView(retryButton, LinearLayout.LayoutParams(-2, -2))
            addView(fullControls)
            addView(context.row().apply {
                addView(lyricButton)
                addView(View(context), LinearLayout.LayoutParams(0, 1, 1f))
                addView(queueButton)
            }, LinearLayout.LayoutParams(-1, -2).apply { topMargin = context.dp(10) })
        }
        addView(ScrollView(context).apply {
            isFillViewport = true
            addView(content)
        }, LinearLayout.LayoutParams(-1, 0, 1f))
    }

    fun render(state: PlaybackUiState) {
        mini.show(state.hasTrack || state.retry)
        miniTitle.text = state.title
        miniOpen.contentDescription = context.getString(R.string.open_current_track, state.title)
        miniArtist.text = state.artist.ifEmpty { state.status }
        miniArtist.show(miniArtist.text.isNotEmpty())
        title.text = state.title
        artist.text = state.artist
        artist.show(state.artist.isNotEmpty())
        lyricsTitle.text = state.title
        lyricsArtist.text = state.artist
        lyricsArtist.show(state.artist.isNotEmpty())
        lyricsHeader.show(state.hasTrack)
        status.text = state.status
        status.show(state.status.isNotEmpty())
        retryButton.show(state.retry)
        previousButton.isEnabled = state.canPrevious
        nextButton.isEnabled = state.canNext
        lyricButton.isEnabled = state.hasTrack
        for (button in listOf(play, miniPlay)) {
            button.isEnabled = state.canPlay
            button.setControlGlyph(if (state.paused) Glyph.Play else Glyph.Pause, filled = button === play)
            button.contentDescription = context.getString(if (state.paused) R.string.play else R.string.pause)
        }
        if (coverUri != state.uri) {
            coverUri = state.uri
            artwork.bind(cover, state.uri, context.dp(480))
            artwork.bind(miniCover, state.uri, context.dp(46))
            artwork.bind(lyricsCover, state.uri, context.dp(62))
        }
    }

    fun layoutControls(inLyrics: Boolean) {
        val destination = if (inLyrics) lyricsControls else fullControls
        if (controls.parent === destination) return
        (controls.parent as? LinearLayout)?.removeView(controls)
        tracking = false
        destination.addView(controls)
    }

    fun position(milliseconds: Long, duration: Long?, seekable: Boolean) {
        val fraction = if (duration == null) 0f else (milliseconds.toDouble() / duration).coerceIn(0.0, 1.0).toFloat()
        miniPosition.progress = (fraction * SEEK_STEPS).roundToInt()
        seek.isEnabled = seekable
        if (!tracking) {
            seek.progress = miniPosition.progress
            preview(milliseconds, duration)
        }
    }

    fun preview(milliseconds: Long, duration: Long?) {
        played.text = DateUtils.formatElapsedTime(milliseconds / 1_000)
        length.text = duration?.let { DateUtils.formatElapsedTime(it / 1_000) } ?: context.getString(R.string.unknown_time)
    }

    private fun SeekBar.paddingForTrack() {
        val thumbRoom = context.dp(8)
        setPadding(thumbRoom, 0, thumbRoom, 0)
    }
}

internal const val SEEK_STEPS = 1_000

private fun TextView.singleLine() = apply {
    maxLines = 1
    ellipsize = TextUtils.TruncateAt.END
}
