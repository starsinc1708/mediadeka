package io.github.starsinc1708.mediadeka.tv

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.os.Bundle
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import io.github.starsinc1708.mediadeka.CANVAS
import io.github.starsinc1708.mediadeka.COPPER
import io.github.starsinc1708.mediadeka.INK
import io.github.starsinc1708.mediadeka.MUTED
import io.github.starsinc1708.mediadeka.RULE
import io.github.starsinc1708.mediadeka.SURFACE
import java.util.Locale

internal sealed interface TvAction {
    class Connect(val server: String, val user: String, val password: String) : TvAction
    data object Disconnect : TvAction
    data object ReloadLibrary : TvAction
    data object LoadNextLibrary : TvAction
    data class Search(val query: String) : TvAction
    data object LoadNextSearch : TvAction
    data class Play(val visible: List<JellyfinTrack>, val index: Int) : TvAction
    data class Add(val track: JellyfinTrack) : TvAction
    data class PlayQueue(val index: Int) : TvAction
    data object TogglePlayPause : TvAction
    data object Previous : TvAction
    data object Next : TvAction
    data class SeekBy(val ms: Long) : TvAction
}

internal data class TvCatalogState(
    val tracks: List<JellyfinTrack> = emptyList(),
    val loading: Boolean = false,
    val error: String? = null,
    val hasMore: Boolean = false,
) {
    fun retryAction(search: Boolean, submittedQuery: String): TvAction = when {
        hasMore && search -> TvAction.LoadNextSearch
        hasMore -> TvAction.LoadNextLibrary
        search -> TvAction.Search(submittedQuery)
        else -> TvAction.ReloadLibrary
    }
}

internal data class TvPlaybackState(
    val queue: List<JellyfinTrack> = emptyList(),
    val currentIndex: Int = -1,
    val positionMs: Long = 0,
    val durationMs: Long? = null,
    val playing: Boolean = false,
    val ready: Boolean = false,
    val buffering: Boolean = false,
    val canPrevious: Boolean = false,
    val canNext: Boolean = false,
    val canSeek: Boolean = false,
    val error: String? = null,
)

internal data class TvUiState(
    val connectedServer: String? = null,
    val connectedUser: String? = null,
    val connecting: Boolean = false,
    val connectionError: String? = null,
    val library: TvCatalogState = TvCatalogState(),
    val search: TvCatalogState = TvCatalogState(),
    val playback: TvPlaybackState = TvPlaybackState(),
)

private enum class TvPage(val title: Int) {
    Library(R.string.tv_library),
    Search(R.string.tv_search),
    Queue(R.string.tv_queue),
    Playing(R.string.tv_now_playing),
    Connection(R.string.tv_connection),
}

private data class TvNowPlaying(
    val title: TextView,
    val detail: TextView,
    val time: TextView,
    val progress: ProgressBar,
    val previous: Button,
    val play: Button,
    val next: Button,
    val back: Button,
    val forward: Button,
)

internal class TvUi(
    private val context: Context,
    private val dispatch: (TvAction) -> Unit,
) {
    val view = context.tvColumn().apply {
        background = context.tvBackdrop()
        descendantFocusability = ViewGroup.FOCUS_AFTER_DESCENDANTS
        setPadding(context.tvDp(40), context.tvDp(24), context.tvDp(40), context.tvDp(24))
    }

    private var state = TvUiState()
    private var page = TvPage.Library
    private var previousPage = TvPage.Library
    private var serverDraft = ""
    private var userDraft = ""
    private var passwordDraft = ""
    private var searchDraft = ""
    private var submittedQuery = ""
    private var restoredQuery: String? = null
    private val focusMemory = mutableMapOf<TvPage, String>()
    private val scrollMemory = mutableMapOf<TvPage, Int>()
    private val controls = linkedMapOf<String, View>()
    private val queueControls = mutableListOf<View>()
    private var scroll: ScrollView? = null
    private var nowPlaying: TvNowPlaying? = null
    private var playerNotice: TextView? = null

    init {
        rebuild()
    }

    fun render(newState: TvUiState) {
        val old = state
        val switchedAccount = old.connectedServer != newState.connectedServer ||
            old.connectedUser != newState.connectedUser
        val changed = switchedAccount || when (shownPage()) {
            TvPage.Connection -> old.connecting != newState.connecting ||
                old.connectionError != newState.connectionError
            TvPage.Library -> old.library != newState.library
            TvPage.Search -> old.search != newState.search
            TvPage.Queue -> old.playback.queue != newState.playback.queue ||
                old.playback.currentIndex != newState.playback.currentIndex
            TvPage.Playing -> false
        }
        if (switchedAccount) {
            passwordDraft = ""
            if (old.connectedServer != null) {
                focusMemory.clear()
                scrollMemory.clear()
                page = TvPage.Library
                previousPage = TvPage.Library
                searchDraft = ""
                submittedQuery = ""
                restoredQuery = null
            }
        } else if (changed) {
            rememberPosition()
        }
        state = newState
        if (changed) rebuild() else updatePlayback()
        searchAfterRestore()
    }

    fun onBack(): Boolean {
        if (state.connectedServer == null || page == TvPage.Library) return false
        show(if (previousPage == page) TvPage.Library else previousPage, back = true)
        return true
    }

    fun saveState(out: Bundle) {
        rememberPosition()
        out.putString("tv.page", page.name)
        out.putString("tv.previousPage", previousPage.name)
        out.putString("tv.server", serverDraft)
        out.putString("tv.user", userDraft)
        out.putString("tv.search", searchDraft)
        out.putString("tv.query", submittedQuery)
        for ((key, focus) in focusMemory) out.putString("tv.focus." + key.name, focus)
        for ((key, offset) in scrollMemory) out.putInt("tv.scroll." + key.name, offset)
    }

    fun restoreState(saved: Bundle?) {
        if (saved == null) return
        page = TvPage.entries.firstOrNull { it.name == saved.getString("tv.page") } ?: TvPage.Library
        previousPage = TvPage.entries.firstOrNull {
            it.name == saved.getString("tv.previousPage")
        } ?: TvPage.Library
        serverDraft = saved.getString("tv.server").orEmpty()
        userDraft = saved.getString("tv.user").orEmpty()
        searchDraft = saved.getString("tv.search").orEmpty()
        submittedQuery = saved.getString("tv.query").orEmpty()
        restoredQuery = submittedQuery.takeIf(String::isNotBlank)
        for (key in TvPage.entries) {
            saved.getString("tv.focus." + key.name)?.let { focusMemory[key] = it }
            scrollMemory[key] = saved.getInt("tv.scroll." + key.name)
        }
        rebuild()
        searchAfterRestore()
    }

    private fun shownPage(): TvPage = if (state.connectedServer == null) TvPage.Connection else page

    private fun show(target: TvPage, back: Boolean = false) {
        if (target == page) return
        rememberPosition()
        hideKeyboard()
        previousPage = if (back) TvPage.Library else page
        page = target
        rebuild()
        searchAfterRestore()
    }

    private fun rememberPosition() {
        val displayed = shownPage()
        (view.findFocus()?.tag as? String)?.let { focusMemory[displayed] = it }
        scroll?.let { scrollMemory[displayed] = it.scrollY }
    }

    private fun rebuild() {
        val displayed = shownPage()
        view.removeAllViews()
        controls.clear()
        queueControls.clear()
        nowPlaying = null
        playerNotice = null
        if (state.connectedServer != null) view.addView(navigation(displayed))

        val bottom = context.tvColumn().apply {
            setPadding(0, context.tvDp(14), 0, context.tvDp(8))
            if (state.connectedServer == null) gravity = Gravity.CENTER_VERTICAL
        }
        val screenScroll = ScrollView(context).apply {
            isFillViewport = true
            isFocusable = false
            descendantFocusability = ViewGroup.FOCUS_AFTER_DESCENDANTS
            isVerticalScrollBarEnabled = false
            addView(bottom, ViewGroup.LayoutParams(MATCH, WRAP))
        }
        scroll = screenScroll
        view.addView(screenScroll, LinearLayout.LayoutParams(MATCH, 0, 1f))
        when (displayed) {
            TvPage.Connection -> bottom.addView(connection())
            TvPage.Library -> bottom.addView(catalog(state.library, search = false))
            TvPage.Search -> bottom.addView(catalog(state.search, search = true))
            TvPage.Queue -> bottom.addView(queue())
            TvPage.Playing -> bottom.addView(playing())
        }

        updatePlayback()
        val navKey = "nav." + displayed.name
        val activeNav = controls[navKey]
        val firstBody = controls.values.firstOrNull { !it.tag.toString().startsWith("nav.") && it.isEnabled }
        val firstDestination = controls["playing.toggle"]?.takeIf { it.isEnabled } ?: firstBody
        controls.filterKeys { it.startsWith("nav.") }.values.forEach { nav ->
            firstDestination?.let { nav.nextFocusDownId = it.id }
        }
        if (activeNav != null && firstDestination != null) firstDestination.nextFocusUpId = activeNav.id
        val preferred = focusMemory[displayed]?.let(controls::get)
        val initial = when {
            preferred?.isEnabled == true -> preferred
            displayed == TvPage.Connection && state.connectedServer == null -> controls["connection.submit"]
                ?.takeIf { serverDraft.isNotBlank() && userDraft.isNotBlank() && it.isEnabled }
                ?: firstBody
            displayed == TvPage.Playing -> controls["playing.toggle"]?.takeIf { it.isEnabled }
                ?: activeNav
            else -> firstBody ?: activeNav
        }
        screenScroll.post {
            if (scroll != screenScroll) return@post
            screenScroll.scrollTo(0, scrollMemory[displayed] ?: 0)
            initial?.requestFocus()
        }
    }

    private fun navigation(displayed: TvPage) = context.tvRow().apply {
        val tabs = TvPage.entries.mapIndexed { index, destination ->
            val selected = displayed == destination
            val tab = button("nav." + destination.name, destination.title) { show(destination) }.apply {
                isSelected = selected
                if (selected) setTextColor(INK)
            }
            val group = context.tvColumn().apply {
                gravity = Gravity.CENTER_HORIZONTAL
                addView(tab, LinearLayout.LayoutParams(MATCH, context.tvDp(50)))
                addView(View(context).apply {
                    background = context.tvShape(if (selected) COPPER else Color.TRANSPARENT, 2)
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                }, LinearLayout.LayoutParams(context.tvDp(30), context.tvDp(3)))
            }
            addView(group, LinearLayout.LayoutParams(0, WRAP, 1f).apply {
                if (index > 0) marginStart = context.tvDp(10)
            })
            tab
        }
        for (index in tabs.indices) {
            tabs[index].nextFocusLeftId = tabs[(index + tabs.lastIndex) % tabs.size].id
            tabs[index].nextFocusRightId = tabs[(index + 1) % tabs.size].id
        }
    }

    private fun connection() = context.tvColumn().apply {
        val panel = context.tvColumn().apply {
            background = context.tvShape(SURFACE, 18, RULE)
            setPadding(context.tvDp(22), context.tvDp(20), context.tvDp(22), context.tvDp(20))
        }
        val panelWidth = (context.resources.configuration.screenWidthDp - 80).coerceIn(1, 620)
        addView(panel, LinearLayout.LayoutParams(context.tvDp(panelWidth), WRAP).apply {
            gravity = Gravity.CENTER_HORIZONTAL
        })
        if (state.connectedServer != null) {
            panel.addView(heading(R.string.tv_connection))
            panel.addView(status(context.getString(
                R.string.tv_account, state.connectedUser.orEmpty(), state.connectedServer.orEmpty(),
            )), spacing(8))
            panel.addView(button("connection.disconnect", R.string.tv_disconnect, TvSurface.Secondary) {
                dispatch(TvAction.Disconnect)
            }, spacing(14, WRAP))
        } else {
            panel.addView(heading(R.string.tv_connect_jellyfin))
            panel.addView(status(context.getString(R.string.tv_connect_intro)), spacing(6))
            addConnectionForm(panel)
        }
    }

    private fun addConnectionForm(panel: LinearLayout) {
        val input = context.tvColumn()
        panel.addView(input, spacing(10))
        val submit = button("connection.submit", R.string.tv_connect, TvSurface.Porcelain) {
            if (serverDraft.isNotBlank() && userDraft.isNotBlank() && !state.connecting) {
                hideKeyboard()
                dispatch(TvAction.Connect(serverDraft.trim(), userDraft.trim(), passwordDraft))
            }
        }
        fun refreshSubmit() {
            submit.isEnabled = !state.connecting && serverDraft.isNotBlank() && userDraft.isNotBlank()
        }
        val server = field(
            "connection.server", R.string.tv_server, R.string.tv_server_hint, serverDraft,
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI, EditorInfo.IME_ACTION_NEXT,
        ) { serverDraft = it; refreshSubmit() }
        val user = field(
            "connection.user", R.string.tv_user, R.string.tv_user, userDraft,
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS, EditorInfo.IME_ACTION_NEXT,
        ) { userDraft = it; refreshSubmit() }
        val password = field(
            "connection.password", R.string.tv_password, R.string.tv_password, passwordDraft,
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD, EditorInfo.IME_ACTION_DONE,
        ) { passwordDraft = it }
        val fields = listOf(server, user, password)
        val labels = listOf(R.string.tv_server, R.string.tv_user, R.string.tv_password)
        for ((index, field) in fields.withIndex()) {
            field.isEnabled = !state.connecting
            input.addView(context.tvText(15f, MUTED).apply {
                setText(labels[index])
                labelFor = field.id
            }, spacing(if (index == 0) 0 else 8))
            input.addView(field, spacing(3))
            val next = fields.getOrNull(index + 1)
            field.nextFocusDownId = next?.id ?: submit.id
            if (index > 0) field.nextFocusUpId = fields[index - 1].id
            field.setOnEditorActionListener { _, action, _ ->
                when {
                    action == EditorInfo.IME_ACTION_NEXT && next != null -> {
                        next.requestFocus()
                        showKeyboard(next)
                        true
                    }
                    action == EditorInfo.IME_ACTION_DONE -> {
                        if (submit.isEnabled) submit.performClick() else hideKeyboard()
                        true
                    }
                    else -> false
                }
            }
        }
        submit.nextFocusUpId = password.id
        refreshSubmit()
        panel.addView(submit, spacing(12, WRAP))
        if (state.connecting) panel.addView(status(context.getString(R.string.tv_connecting)), spacing(8))
        state.connectionError?.let { panel.addView(status(it), spacing(8)) }
    }

    private fun catalog(snapshot: TvCatalogState, search: Boolean) = context.tvColumn().apply {
        addView(heading(if (search) R.string.tv_search else R.string.tv_library))
        val top = if (search) {
            searchBar(this)
        } else {
            val refresh = button("library.refresh", R.string.tv_refresh, TvSurface.Secondary) {
                dispatch(TvAction.ReloadLibrary)
            }
            refresh.isEnabled = !snapshot.loading
            addView(refresh, spacing(8, WRAP))
            refresh
        }

        val failure = snapshot.error
        if (failure != null) {
            addView(status(failure), spacing(10))
            addView(button(if (search) "search.retry" else "library.retry", R.string.tv_retry, TvSurface.Secondary) {
                dispatch(snapshot.retryAction(search, submittedQuery))
            }, spacing(8, WRAP))
        }
        val idleMessage = when {
            search && submittedQuery.isEmpty() -> R.string.tv_search_prompt
            snapshot.loading && snapshot.tracks.isEmpty() -> R.string.tv_loading
            snapshot.loading -> R.string.tv_loading_more
            failure != null -> null
            snapshot.tracks.isEmpty() && search -> R.string.tv_search_empty
            snapshot.tracks.isEmpty() -> R.string.tv_library_empty
            else -> null
        }
        idleMessage?.let { addView(status(context.getString(it)), spacing(12)) }

        val rows = snapshot.tracks.mapIndexed { index, track ->
            catalogRow(this, snapshot.tracks, track, index, search)
        }
        val more = if (snapshot.hasMore && failure == null) {
            val action = button(
                if (search) "search.more" else "library.more", R.string.tv_load_more, TvSurface.Secondary,
            ) {
                dispatch(if (search) TvAction.LoadNextSearch else TvAction.LoadNextLibrary)
            }
            action.isEnabled = !snapshot.loading
            addView(action, spacing(10, WRAP))
            action
        } else null
        wireRows(rows, top, more)
        addPlayerNotice(this)
    }

    private fun searchBar(parent: LinearLayout): View {
        val row = context.tvRow()
        val input = field(
            "search.field", R.string.tv_track_query_hint, R.string.tv_track_query_hint, searchDraft,
            InputType.TYPE_CLASS_TEXT, EditorInfo.IME_ACTION_SEARCH,
        ) { searchDraft = it }
        val submit = button("search.submit", R.string.tv_find_tracks, TvSurface.Porcelain, action = ::submitSearch)
        input.setOnEditorActionListener { _, action, event ->
            val entered = event != null && event.keyCode == KeyEvent.KEYCODE_ENTER && event.action == KeyEvent.ACTION_DOWN
            if (action == EditorInfo.IME_ACTION_SEARCH || entered) {
                submitSearch()
                true
            } else false
        }
        row.addView(input, LinearLayout.LayoutParams(0, WRAP, 1f))
        row.addView(submit, LinearLayout.LayoutParams(WRAP, WRAP).apply { marginStart = context.tvDp(10) })
        input.nextFocusRightId = submit.id
        submit.nextFocusLeftId = input.id
        parent.addView(row, spacing(10))
        return submit
    }

    private fun searchAfterRestore() {
        if (state.connectedServer == null || page != TvPage.Search) return
        val query = restoredQuery ?: return
        restoredQuery = null
        dispatch(TvAction.Search(query))
    }

    private fun submitSearch() {
        restoredQuery = null
        submittedQuery = searchDraft.trim()
        hideKeyboard()
        controls["search.submit"]?.requestFocus()
        dispatch(TvAction.Search(submittedQuery))
    }

    private fun catalogRow(
        parent: LinearLayout, tracks: List<JellyfinTrack>, track: JellyfinTrack, index: Int, search: Boolean,
    ): List<View> {
        val key = (if (search) "search.track." else "library.track.") + track.id
        val row = context.tvRow().apply {
            background = context.tvShape(SURFACE, 12, RULE)
            setPadding(context.tvDp(14), context.tvDp(6), context.tvDp(6), context.tvDp(6))
        }
        val metadata = context.tvColumn().apply {
            addView(context.tvText(19f, bold = true).apply { text = track.title; ellipsizeLine() })
            val detail = track.detail()
            if (detail.isNotEmpty()) addView(context.tvText(15f, MUTED).apply { text = detail; ellipsizeLine() })
        }
        row.addView(metadata, LinearLayout.LayoutParams(0, WRAP, 1f).apply { marginEnd = context.tvDp(10) })
        val play = button(key + ".play", R.string.tv_play_track, TvSurface.Secondary) {
            dispatch(TvAction.Play(tracks, index))
        }.apply { contentDescription = context.getString(R.string.tv_play_named, track.title) }
        val add = button(key + ".add", R.string.tv_add_track) {
            dispatch(TvAction.Add(track))
        }.apply { contentDescription = context.getString(R.string.tv_add_named, track.title) }
        play.nextFocusRightId = add.id
        add.nextFocusLeftId = play.id
        row.addView(play, LinearLayout.LayoutParams(WRAP, WRAP))
        row.addView(add, LinearLayout.LayoutParams(WRAP, WRAP).apply { marginStart = context.tvDp(6) })
        parent.addView(row, spacing(8))
        queueControls.addAll(listOf(play, add))
        return listOf(play, add)
    }

    private fun queue() = context.tvColumn().apply {
        addView(heading(R.string.tv_queue))
        val playback = state.playback
        if (playback.queue.isEmpty()) addView(status(context.getString(R.string.tv_queue_empty)), spacing(8))
        val rows = playback.queue.mapIndexed { index, track ->
            val selected = playback.currentIndex == index
            val label = context.getString(R.string.tv_queue_numbered, index + 1, track.title)
            val item = button("queue.$index", label, TvSurface.Secondary) {
                dispatch(TvAction.PlayQueue(index))
            }.apply {
                gravity = Gravity.CENTER_VERTICAL or Gravity.START
                isSelected = selected
                ellipsizeLine()
                contentDescription = if (selected) context.getString(R.string.tv_queue_current, label) else label
            }
            addView(context.tvRow().apply {
                addView(View(context).apply {
                    background = context.tvShape(if (selected) COPPER else Color.TRANSPARENT, 2)
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                }, LinearLayout.LayoutParams(context.tvDp(4), context.tvDp(32)).apply {
                    marginEnd = context.tvDp(8)
                })
                addView(item, LinearLayout.LayoutParams(0, WRAP, 1f))
            }, spacing(8))
            queueControls.add(item)
            listOf<View>(item)
        }
        val nav = controls["nav.Queue"]
        if (nav != null) wireRows(rows, nav, null)
        addPlayerNotice(this)
    }

    private fun playing() = context.tvColumn().apply {
        addView(heading(R.string.tv_now_playing))
        val panel = context.tvRow().apply {
            background = context.tvShape(SURFACE, 18, RULE)
            setPadding(context.tvDp(18), context.tvDp(18), context.tvDp(18), context.tvDp(18))
        }
        panel.addView(ImageView(context).apply {
            background = context.tvShape(CANVAS, 14, RULE)
            setImageResource(R.drawable.ic_mediadeka)
            setPadding(context.tvDp(32), context.tvDp(32), context.tvDp(32), context.tvDp(32))
            scaleType = ImageView.ScaleType.FIT_CENTER
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }, LinearLayout.LayoutParams(context.tvDp(148), context.tvDp(148)).apply {
            marginEnd = context.tvDp(20)
        })
        val title = context.tvText(34f, bold = true).apply { ellipsizeLine() }
        val detail = context.tvText(19f, MUTED).apply { ellipsizeLine() }
        val time = context.tvText(16f, MUTED)
        val progress = ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 1000
            progressTintList = ColorStateList.valueOf(COPPER)
            progressBackgroundTintList = ColorStateList.valueOf(RULE)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        panel.addView(context.tvColumn().apply {
            addView(title)
            addView(detail, spacing(4))
            addView(progress, spacing(18, height = context.tvDp(6)))
            addView(time, spacing(5))
        }, LinearLayout.LayoutParams(0, WRAP, 1f))
        addView(panel, spacing(10))
        val previous = button("playing.previous", R.string.tv_previous, TvSurface.Secondary) {
            dispatch(TvAction.Previous)
        }.apply { contentDescription = context.getString(R.string.tv_previous_description) }
        val back = button("playing.back", R.string.tv_seek_backward) {
            dispatch(TvAction.SeekBy(-10_000))
        }.apply { contentDescription = context.getString(R.string.tv_seek_back_description) }
        val play = button("playing.toggle", R.string.tv_play, TvSurface.Porcelain, 26) {
            dispatch(TvAction.TogglePlayPause)
        }
        val forward = button("playing.forward", R.string.tv_seek_forward) {
            dispatch(TvAction.SeekBy(10_000))
        }.apply { contentDescription = context.getString(R.string.tv_seek_forward_description) }
        val next = button("playing.next", R.string.tv_next, TvSurface.Secondary) {
            dispatch(TvAction.Next)
        }.apply { contentDescription = context.getString(R.string.tv_next_description) }
        val keys = listOf(previous, back, play, forward, next)
        val transport = context.tvRow()
        for ((index, action) in keys.withIndex()) {
            transport.addView(action, LinearLayout.LayoutParams(WRAP, context.tvDp(56)).apply {
                if (index > 0) marginStart = context.tvDp(8)
            })
        }
        addView(transport, spacing(12))
        addPlayerNotice(this)
        nowPlaying = TvNowPlaying(title, detail, time, progress, previous, play, next, back, forward)
    }

    private fun updatePlayback() {
        val playback = state.playback
        val focused = view.findFocus()
        for (action in queueControls) action.isEnabled = playback.ready
        val notice = when {
            playback.error != null -> playback.error
            !playback.ready -> context.getString(R.string.tv_waiting_player)
            playback.buffering -> context.getString(R.string.tv_buffering)
            else -> null
        }
        playerNotice?.apply {
            text = notice
            visibility = if (notice == null) View.GONE else View.VISIBLE
        }
        nowPlaying?.let {
            val current = playback.queue.getOrNull(playback.currentIndex)
            it.title.text = current?.title ?: context.getString(R.string.tv_no_track)
            it.detail.text = current?.detail().orEmpty()
            it.detail.visibility = if (it.detail.text.isEmpty()) View.GONE else View.VISIBLE
            val duration = playback.durationMs?.takeIf { time -> time > 0 }
            it.time.text = context.getString(
                R.string.tv_more_time, formatTime(playback.positionMs),
                duration?.let(::formatTime) ?: context.getString(R.string.tv_unknown_time),
            )
            it.time.visibility = if (current == null) View.GONE else View.VISIBLE
            it.progress.visibility = it.time.visibility
            it.progress.progress = duration?.let { time ->
                (playback.positionMs.toDouble() / time * it.progress.max).toInt().coerceIn(0, it.progress.max)
            } ?: 0
            it.play.setText(if (playback.playing) R.string.tv_pause else R.string.tv_play)
            it.play.isEnabled = playback.ready && playback.queue.isNotEmpty()
            it.previous.isEnabled = playback.ready && playback.canPrevious
            it.next.isEnabled = playback.ready && playback.canNext
            it.back.isEnabled = playback.ready && playback.canSeek
            it.forward.isEnabled = playback.ready && playback.canSeek
            val enabled = listOf(it.previous, it.back, it.play, it.forward, it.next).filter { action -> action.isEnabled }
            for ((index, action) in enabled.withIndex()) {
                action.nextFocusLeftId = enabled[(index + enabled.lastIndex) % enabled.size].id
                action.nextFocusRightId = enabled[(index + 1) % enabled.size].id
                action.nextFocusUpId = controls["nav.Playing"]?.id ?: View.NO_ID
            }
            val first = it.play.takeIf { action -> action.isEnabled } ?: enabled.firstOrNull()
            if (first != null) controls["nav.Playing"]?.nextFocusDownId = first.id
        }
        if (focused?.isEnabled == false) {
            (nowPlaying?.play?.takeIf { it.isEnabled } ?: controls["nav." + shownPage().name])?.requestFocus()
        }
    }

    private fun addPlayerNotice(parent: LinearLayout): TextView =
        status("").apply {
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            parent.addView(this, spacing(8))
            playerNotice = this
        }

    private fun wireRows(rows: List<List<View>>, top: View, footer: View?) {
        rows.forEachIndexed { index, line ->
            line.forEachIndexed { column, action ->
                action.nextFocusUpId = rows.getOrNull(index - 1)?.getOrNull(column)?.id ?: top.id
                action.nextFocusDownId = rows.getOrNull(index + 1)?.getOrNull(column)?.id
                    ?: footer?.id ?: View.NO_ID
            }
        }
        rows.firstOrNull()?.firstOrNull()?.let { top.nextFocusDownId = it.id }
        rows.lastOrNull()?.firstOrNull()?.let { footer?.nextFocusUpId = it.id }
    }

    private fun field(
        key: String, label: Int, hint: Int, value: String, type: Int, action: Int, changed: (String) -> Unit,
    ) = EditText(context).apply {
        tag = key
        id = View.generateViewId()
        controls[key] = this
        setSingleLine()
        inputType = type
        imeOptions = action or EditorInfo.IME_FLAG_NO_EXTRACT_UI
        typeface = context.tvTypeface()
        textSize = 17f
        setTextColor(INK)
        setHintTextColor(MUTED)
        setHint(hint)
        contentDescription = context.getString(label)
        minimumHeight = context.tvDp(52)
        setPadding(context.tvDp(14), context.tvDp(6), context.tvDp(14), context.tvDp(6))
        backgroundTintList = null
        background = context.tvInputBackground()
        showSoftInputOnFocus = false
        isSaveEnabled = false
        setText(value)
        setSelection(text.length)
        setOnClickListener { showKeyboard(this) }
        setOnKeyListener { _, keyCode, event ->
            if (keyCode == KeyEvent.KEYCODE_DPAD_CENTER && event.action == KeyEvent.ACTION_UP) {
                showKeyboard(this)
                true
            } else false
        }
        addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) { changed(s?.toString().orEmpty()) }
        })
    }

    private fun showKeyboard(field: EditText) {
        field.requestFocus()
        context.getSystemService(InputMethodManager::class.java)?.showSoftInput(field, InputMethodManager.SHOW_IMPLICIT)
    }

    private fun hideKeyboard() {
        context.getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(view.windowToken, 0)
    }

    private fun button(
        key: String, label: Int, role: TvSurface = TvSurface.Ghost, radius: Int = 12, action: () -> Unit,
    ) = button(key, context.getString(label), role, radius, action)

    private fun button(
        key: String, label: CharSequence, role: TvSurface = TvSurface.Ghost, radius: Int = 12, action: () -> Unit,
    ) = context.tvButton(label, role, radius, action).apply {
        id = View.generateViewId()
        tag = key
        controls[key] = this
    }

    private fun heading(label: Int) = context.tvText(31f, bold = true).apply { setText(label) }

    private fun status(message: String) = context.tvText(17f, MUTED).apply { text = message }

    private fun spacing(top: Int, width: Int = MATCH, height: Int = WRAP) =
        LinearLayout.LayoutParams(width, height).apply { topMargin = context.tvDp(top) }

    private fun TextView.ellipsizeLine() {
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
    }

    private fun JellyfinTrack.detail(): String = listOf(artist, album).filter(String::isNotBlank).joinToString(" · ")

    private fun formatTime(milliseconds: Long): String {
        val seconds = milliseconds.coerceAtLeast(0) / 1000
        return String.format(Locale.ROOT, "%d:%02d", seconds / 60, seconds % 60)
    }

    private companion object {
        const val MATCH = ViewGroup.LayoutParams.MATCH_PARENT
        const val WRAP = ViewGroup.LayoutParams.WRAP_CONTENT
    }
}
