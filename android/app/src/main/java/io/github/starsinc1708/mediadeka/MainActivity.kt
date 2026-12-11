package io.github.starsinc1708.mediadeka

import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.text.format.DateUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.BaseAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.PopupMenu
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.fragment.app.FragmentActivity
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import androidx.mediarouter.app.MediaRouteButton
import com.google.android.gms.cast.framework.CastButtonFactory
import com.google.common.util.concurrent.ListenableFuture
import java.text.NumberFormat
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.ForkJoinPool
import java.util.concurrent.Future

class MainActivity : FragmentActivity() {
    private val reader = Executors.newSingleThreadExecutor()
    private val lyricsReader = Executors.newSingleThreadExecutor()
    private val handler = Handler(Looper.getMainLooper())
    private val uiExecutor = Executor { handler.post(it) }
    private val trackNumberFormat = NumberFormat.getIntegerInstance()
    private var scan: Future<*>? = null
    private var scanRevision = 0
    private var active = false
    private var catalog = LocalCatalog(emptyList())
    private var libraryState = LoadState.Loading
    private var requestedPermission = false
    private var controller: MediaController? = null
    private var connection: ListenableFuture<MediaController>? = null
    private var controllerFailed = false
    private var seekTarget: SeekTarget? = null

    private var base: Route = Route.Library
    private val stack = ArrayDeque<Route>()
    private val route get() = stack.lastOrNull() ?: base
    private val offsets = mutableMapOf<Route, Pair<Int, Int>>()
    private var libraryCategory = Category.Tracks
    private var searchCategory = Category.Tracks
    private var artistCategory = Category.Tracks
    private var query = ""
    private var trackContext = emptyList<LocalTrack>()
    private var lastMediaId: String? = null
    private var keyboardVisible = false
    private val navigationBack = object : OnBackPressedCallback(false) {
        override fun handleOnBackPressed() {
            if (stack.isNotEmpty()) back() else openBase(Route.Library)
        }
    }

    private lateinit var artwork: LocalArtwork
    private lateinit var lyrics: LocalLyrics
    private var lyricsMediaId: String? = null
    private var lyricsRevision = 0
    private var selectingLyricsFor: String? = null
    private var lyricsState = LoadState.Ready
    private var lines = emptyList<LyricLine>()
    private var activeLine = -1

    private val browserCastButton by lazy(LazyThreadSafetyMode.NONE) { createCastButton() }
    private lateinit var browser: LinearLayout
    private lateinit var footer: LinearLayout
    private lateinit var navigation: LinearLayout
    private lateinit var panels: PlaybackPanels
    private lateinit var list: ListView
    private lateinit var adapter: CatalogAdapter
    private lateinit var message: TextView
    private lateinit var recovery: Button

    private val playerListener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            if (player !== controller) return
            val changedTrack = currentId() != lastMediaId
            lastMediaId = currentId()
            renderPlayback()
            if (route == Route.Lyrics && changedTrack) loadLyrics()
            if (route != Route.Lyrics &&
                (changedTrack || events.containsAny(Player.EVENT_AVAILABLE_COMMANDS_CHANGED, Player.EVENT_TIMELINE_CHANGED))
            ) renderRows()
        }
    }

    private val ticker = object : Runnable {
        override fun run() {
            if (!active) return
            renderPosition()
            handler.postDelayed(this, 350)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        onBackPressedDispatcher.addCallback(this, navigationBack)
        base = if (savedInstanceState?.getBoolean("searchPage") == true) Route.Search else Route.Library
        query = savedInstanceState?.getString("query").orEmpty()
        searchCategory = Category.entries[savedInstanceState?.getInt("searchCategory") ?: 0]
        libraryCategory = Category.entries[savedInstanceState?.getInt("libraryCategory") ?: 0]
        selectingLyricsFor = savedInstanceState?.getString("lyricsSelection")
        savedInstanceState?.getStringArrayList("detailRoutes")?.mapNotNull(::restoreRoute)?.let { stack.addAll(it) }
        requestedPermission = getPreferences(MODE_PRIVATE).getBoolean("askedForAudio", false)
        artwork = LocalArtwork(this)
        lyrics = LocalLyrics(applicationContext)
        setContentView(createScreen())
        renderRoute()
        renderPlayback()
    }

    override fun onStart() {
        super.onStart()
        active = true
        connect()
        loadLibrary()
        handler.post(ticker)
    }

    override fun onStop() {
        active = false
        rememberOffset()
        handler.removeCallbacks(ticker)
        scanRevision++
        scan?.cancel(true)
        scan = null
        lyricsRevision++
        lyricsMediaId = null
        seekTarget = null
        disconnect()
        super.onStop()
    }

    override fun onDestroy() {
        reader.shutdownNow()
        lyricsReader.shutdownNow()
        artwork.close()
        super.onDestroy()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        rememberOffset()
        outState.putBoolean("searchPage", base == Route.Search)
        outState.putString("query", query)
        outState.putInt("searchCategory", searchCategory.ordinal)
        outState.putInt("libraryCategory", libraryCategory.ordinal)
        outState.putString("lyricsSelection", selectingLyricsFor)
        outState.putStringArrayList("detailRoutes", ArrayList(stack.mapNotNull(::saveRoute)))
        super.onSaveInstanceState(outState)
    }

    @Deprecated("The Activity receives the audio permission result")
    override fun onRequestPermissionsResult(code: Int, permissions: Array<String>, results: IntArray) {
        super.onRequestPermissionsResult(code, permissions, results)
        if (code == AUDIO_PERMISSION && active) loadLibrary()
    }

    @Deprecated("The Activity receives the document URI")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != LYRICS_DOCUMENT) return
        val id = selectingLyricsFor
        selectingLyricsFor = null
        val uri = data?.data
        if (resultCode != RESULT_OK || id == null || uri == null) return
        val revision = ++lyricsRevision
        if (id != lastMediaId) lines = emptyList()
        lyricsMediaId = id
        lyricsState = LoadState.Loading
        renderLyrics()
        lyricsReader.submit {
            val result = runCatching {
                val imported = lyrics.read(uri)
                require(imported.isNotEmpty())
                lyrics.remember(id, uri)
                imported
            }
            handler.post {
                if (revision == lyricsRevision && lyricsMediaId == id) applyLyrics(result)
            }
        }
    }

    private fun connect() {
        disconnect()
        controllerFailed = false
        val token = SessionToken(this, ComponentName(this, PlaybackService::class.java))
        val pending = MediaController.Builder(this, token)
            .setListener(object : MediaController.Listener {
                override fun onDisconnected(controller: MediaController) {
                    if (this@MainActivity.controller === controller) {
                        disconnect()
                        controllerFailed = true
                        renderPlayback()
                        renderRows()
                    }
                }
            }).buildAsync()
        connection = pending
        renderPlayback()
        pending.addListener({
            if (active && connection === pending) {
                controller = runCatching { pending.get() }.getOrNull()
                controllerFailed = controller == null
                controller?.addListener(playerListener)
                lastMediaId = currentId()
                renderPlayback()
                renderRows()
                if (route == Route.Lyrics) loadLyrics()
            }
        }, uiExecutor)
    }

    private fun disconnect() {
        val pending = connection
        connection = null
        controller?.removeListener(playerListener)
        controller = null
        if (pending != null) MediaController.releaseFuture(pending)
    }

    private fun loadLibrary() {
        val revision = ++scanRevision
        scan?.cancel(true)
        if (!canReadAudio()) {
            catalog = LocalCatalog(emptyList())
            libraryState = LoadState.Permission
            renderCatalogAfterScan()
            return
        }
        libraryState = LoadState.Loading
        renderRows()
        val context = applicationContext
        scan = reader.submit {
            val result = runCatching { LocalCatalog(LocalLibrary.read(context)) }
            handler.post {
                if (!active || scanRevision != revision) return@post
                val permitted = canReadAudio()
                catalog = result.getOrNull()?.takeIf { permitted } ?: LocalCatalog(emptyList())
                libraryState = when {
                    !permitted -> LoadState.Permission
                    result.isFailure -> LoadState.Error
                    else -> LoadState.Ready
                }
                renderCatalogAfterScan()
            }
        }
    }

    private fun renderCatalogAfterScan() {
        rememberOffset()
        if (route is Route.AlbumPage || route is Route.ArtistPage) renderRoute()
        else renderRows()
    }

    private fun canReadAudio() =
        checkSelfPermission(LocalLibrary.readPermission()) == PackageManager.PERMISSION_GRANTED

    @Suppress("DEPRECATION")
    private fun requestLibraryAccess() {
        val permission = LocalLibrary.readPermission()
        if (requestedPermission && !shouldShowRequestPermissionRationale(permission)) {
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
        } else {
            requestedPermission = true
            getPreferences(MODE_PRIVATE).edit().putBoolean("askedForAudio", true).apply()
            requestPermissions(arrayOf(permission), AUDIO_PERMISSION)
        }
    }

    private fun openBase(next: Route) {
        if (base == next && stack.isEmpty()) return
        rememberOffset()
        hideKeyboard()
        stack.clear()
        base = next
        renderRoute()
    }

    private fun push(next: Route) {
        rememberOffset()
        hideKeyboard()
        if (next is Route.ArtistPage) artistCategory = Category.Tracks
        stack.addLast(next)
        renderRoute()
    }

    private fun back() {
        rememberOffset()
        hideKeyboard()
        if (stack.isNotEmpty()) stack.removeLast()
        renderRoute()
    }

    private fun hideKeyboard() {
        currentFocus?.let {
            getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(it.windowToken, 0)
            it.clearFocus()
        }
    }

    private fun rememberOffset() {
        if (!::list.isInitialized || route == Route.NowPlaying || route == Route.Lyrics) return
        offsets[route] = list.firstVisiblePosition to (list.getChildAt(0)?.top ?: 0)
    }

    @Suppress("DEPRECATION")
    private fun createScreen(): View {
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        val root = column().apply {
            isFocusableInTouchMode = true
            background = backdrop()
            setOnApplyWindowInsetsListener { view, applied ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    val bars = applied.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                    val ime = applied.getInsets(WindowInsets.Type.ime())
                    view.setPadding(bars.left, bars.top, bars.right, maxOf(ime.bottom, bars.bottom))
                    keyboardVisible = applied.isVisible(WindowInsets.Type.ime())
                    updateFooter()
                } else {
                    view.setPadding(applied.systemWindowInsetLeft, applied.systemWindowInsetTop,
                        applied.systemWindowInsetRight, applied.systemWindowInsetBottom)
                }
                applied
            }
        }
        panels = PlaybackPanels(
            this, artwork, createCastButton(),
            open = { push(Route.NowPlaying) }, close = ::back,
            queue = { push(Route.Queue) }, lyrics = { push(Route.Lyrics) },
            retry = ::connect, toggle = ::togglePlayback,
            previous = { controller?.takeIf { it.isCommandAvailable(Player.COMMAND_SEEK_TO_PREVIOUS) }?.seekToPrevious() },
            next = { controller?.takeIf { it.isCommandAvailable(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM) }?.seekToNextMediaItem() },
            beginSeek = { seekTarget = positionTarget() },
            seekTo = { progress, tracking ->
                val target = if (tracking) seekTarget else positionTarget()
                if (target != null) {
                    panels.preview(target.at(progress), target.duration)
                    if (!tracking) controller?.seekTo(target.at(progress))
                }
            },
            finishSeek = { progress ->
                val target = seekTarget
                seekTarget = null
                if (target != null && target == positionTarget()) controller?.seekTo(target.at(progress))
                renderPosition()
            },
        )
        browser = column()
        val content = FrameLayout(this).apply {
            addView(browser, FrameLayout.LayoutParams(-1, -1))
            addView(panels.full, FrameLayout.LayoutParams(-1, -1))
        }
        root.addView(content, LinearLayout.LayoutParams(-1, 0, 1f))
        navigation = row()
        footer = column().apply {
            addView(panels.mini, LinearLayout.LayoutParams(-1, -2).apply {
                marginStart = dp(12)
                marginEnd = dp(12)
                topMargin = dp(5)
            })
            addView(navigation, LinearLayout.LayoutParams(-1, -2).apply {
                marginStart = dp(20)
                marginEnd = dp(20)
            })
        }
        root.addView(footer)
        return root
    }

    private fun updateFooter() {
        if (::footer.isInitialized) footer.show(!keyboardVisible && route != Route.NowPlaying &&
            route != Route.Queue && route != Route.Lyrics)
    }

    private fun renderRoute() {
        val page = route
        navigationBack.isEnabled = stack.isNotEmpty() || base != Route.Library
        seekTarget = null
        panels.layoutControls(page == Route.Lyrics)
        panels.full.show(page == Route.NowPlaying)
        browser.show(page != Route.NowPlaying)
        updateFooter()
        navigation.removeAllViews()
        navigation.addView(navButton(R.string.search, Glyph.Search, base == Route.Search) { openBase(Route.Search) },
            LinearLayout.LayoutParams(0, -2, 1f))
        navigation.addView(navButton(R.string.library, Glyph.Library, base == Route.Library) { openBase(Route.Library) },
            LinearLayout.LayoutParams(0, -2, 1f))
        if (page == Route.NowPlaying) return

        browser.removeAllViews()
        if (page == Route.Library || page == Route.Search) addBrowserHeader(page == Route.Search) else addBackHeader(page)
        if (page == Route.Lyrics) browser.addView(panels.lyricsHeader)
        message = text(15f, MUTED).apply {
            setPadding(dp(20), dp(10), dp(20), dp(2))
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }
        recovery = action(R.string.refresh, secondary = true) {
            when {
                route == Route.Lyrics -> selectLyrics()
                libraryState == LoadState.Permission -> requestLibraryAccess()
                else -> loadLibrary()
            }
        }
        browser.addView(message)
        browser.addView(recovery, LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(8) })
        list = ListView(this).apply {
            divider = null
            setPadding(dp(14), 0, dp(14), dp(6))
            clipToPadding = false
            itemsCanFocus = true
        }
        adapter = CatalogAdapter()
        if (page is Route.AlbumPage) {
            catalog.albums.firstOrNull { it.key == page.key }?.let { list.addHeaderView(albumHeader(it), null, false) }
        }
        list.adapter = adapter
        browser.addView(list, LinearLayout.LayoutParams(-1, 0, 1f))
        if (page == Route.Lyrics) browser.addView(panels.lyricsControls)
        if (page == Route.Lyrics) loadLyrics() else renderRows()
        offsets[page]?.let { (index, offset) -> list.setSelectionFromTop(index, offset) }
    }

    private fun navButton(name: Int, icon: Glyph, selected: Boolean, click: () -> Unit): View = column().apply {
        gravity = Gravity.CENTER
        minimumHeight = dp(58)
        background = ghostBackground()
        contentDescription = getString(name)
        isSelected = selected
        isFocusable = true
        setOnClickListener { click() }
        val color = if (selected) COPPER else MUTED
        addView(ImageView(this@MainActivity).apply {
            setGlyph(icon, color)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }, LinearLayout.LayoutParams(dp(23), dp(23)))
        addView(text(12f, if (selected) INK else MUTED).apply {
            setText(name)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }, LinearLayout.LayoutParams(-2, -2))
        addView(selectionMark(selected), LinearLayout.LayoutParams(dp(18), dp(2)).apply {
            topMargin = dp(3)
        })
    }

    private fun createCastButton(): View = MediaRouteButton(this).apply {
        background = ghostBackground()
        visibility = View.INVISIBLE
        CastButtonFactory.setUpMediaRouteButton(this@MainActivity, ForkJoinPool.commonPool(), this)
            .addOnSuccessListener(uiExecutor) { visibility = View.VISIBLE }
    }

    private fun LinearLayout.addBrowserCastButton() {
        val button = browserCastButton
        (button.parent as? ViewGroup)?.removeView(button)
        addView(button, LinearLayout.LayoutParams(dp(48), dp(48)))
    }

    private fun addBrowserHeader(isSearch: Boolean) {
        val header = column().apply { setPadding(dp(18), 0, dp(18), 0) }
        header.addView(row().apply {
            addView(ImageView(this@MainActivity).apply {
                setImageResource(R.drawable.ic_mediadeka)
                importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            }, LinearLayout.LayoutParams(dp(22), dp(22)))
            addView(text(15f, MUTED, bold = true).apply {
                setText(R.string.app_name)
                setPadding(dp(6), 0, 0, 0)
            }, LinearLayout.LayoutParams(0, -2, 1f))
            addBrowserCastButton()
        })
        header.addView(text(36f, bold = true).apply {
            setText(if (isSearch) R.string.search else R.string.library)
            markHeading()
        })
        if (isSearch) header.addView(searchField(), LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(8) })
        header.addView(categoryTabs(Category.entries, if (isSearch) searchCategory else libraryCategory) { category ->
            if (isSearch) searchCategory = category else libraryCategory = category
        })
        browser.addView(header)
    }

    private fun searchField(): View = row().apply {
        val container = this
        background = recessedInput(focused = false)
        minimumHeight = dp(50)
        setPadding(dp(12), 0, 0, 0)
        val searchIcon = ImageView(this@MainActivity).apply {
            setGlyph(Glyph.Search, MUTED)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        addView(searchIcon, LinearLayout.LayoutParams(dp(22), dp(22)))
        val field = EditText(this@MainActivity).apply {
            background = null
            minimumHeight = dp(50)
            inputType = InputType.TYPE_CLASS_TEXT
            imeOptions = EditorInfo.IME_ACTION_SEARCH
            setSingleLine(true)
            setTextColor(INK)
            setHintTextColor(MUTED)
            typeface = resources.getFont(R.font.golos_text)
            textSize = 17f
            setPadding(dp(10), 0, 0, 0)
            setHint(R.string.search_hint)
            setText(query)
            setOnFocusChangeListener { _, focused ->
                container.background = recessedInput(focused)
                searchIcon.setGlyph(Glyph.Search, if (focused) INK else MUTED)
            }
            setOnEditorActionListener { _, action, _ ->
                if (action == EditorInfo.IME_ACTION_SEARCH) { hideKeyboard(); true } else false
            }
        }
        addView(field, LinearLayout.LayoutParams(0, -2, 1f))
        val clear = iconButton(Glyph.Clear, R.string.clear_search) {
            field.text.clear()
            field.requestFocus()
        }
        clear.visibility = if (query.isEmpty()) View.INVISIBLE else View.VISIBLE
        addView(clear, LinearLayout.LayoutParams(dp(48), dp(48)))
        field.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                query = s?.toString().orEmpty()
                clear.visibility = if (query.isEmpty()) View.INVISIBLE else View.VISIBLE
                renderRows()
                list.setSelection(0)
            }
            override fun afterTextChanged(s: Editable?) = Unit
        })
    }

    private fun categoryTabs(categories: List<Category>, selected: Category, choose: (Category) -> Unit): View {
        val tabRow = row()
        for (category in categories) {
            val tab = column().apply {
                gravity = Gravity.CENTER
                background = ghostBackground(8)
                contentDescription = getString(category.label)
                isFocusable = true
                minimumHeight = dp(48)
                addView(text(14f, MUTED, bold = true).apply {
                    setText(category.label)
                    gravity = Gravity.CENTER
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                }, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(11) })
                addView(selectionMark(false), LinearLayout.LayoutParams(dp(24), dp(3)).apply {
                    topMargin = dp(9)
                })
            }
            markTab(tab, category == selected)
            tab.setOnClickListener {
                choose(category)
                for (index in categories.indices) markTab(tabRow.getChildAt(index) as LinearLayout, categories[index] == category)
                renderRows()
                list.setSelection(0)
            }
            tabRow.addView(tab, LinearLayout.LayoutParams(0, -2, 1f))
        }
        return tabRow
    }

    private fun markTab(view: LinearLayout, selected: Boolean) {
        view.isSelected = selected
        (view.getChildAt(0) as TextView).setTextColor(if (selected) INK else MUTED)
        view.getChildAt(1).visibility = if (selected) View.VISIBLE else View.INVISIBLE
    }

    private fun selectionMark(selected: Boolean) = View(this).apply {
        background = surface(COPPER, 2)
        visibility = if (selected) View.VISIBLE else View.INVISIBLE
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    private fun addBackHeader(page: Route) {
        browser.addView(row().apply {
            setPadding(dp(8), dp(2), dp(10), 0)
            addView(iconButton(Glyph.Back, R.string.back, action = ::back), LinearLayout.LayoutParams(dp(48), dp(48)))
            val title = when (page) {
                Route.Queue -> R.string.queue
                Route.Lyrics -> R.string.lyrics
                is Route.ArtistPage -> R.string.artist
                else -> null
            }
            if (title != null) {
                addView(text(19f, bold = true).apply { setText(title); markHeading() },
                    LinearLayout.LayoutParams(0, -2, 1f))
            } else {
                addView(View(this@MainActivity), LinearLayout.LayoutParams(0, 1, 1f))
            }
            addBrowserCastButton()
        })
        if (page is Route.ArtistPage) {
            val artist = catalog.artists.firstOrNull { it.key == page.key } ?: return
            browser.addView(column().apply {
                setPadding(dp(18), 0, dp(18), 0)
                addView(row().apply {
                    val image = cover(12, 32)
                    artwork.bind(image, artist.albums.firstOrNull()?.tracks?.firstOrNull()?.uri ?: artist.tracks.firstOrNull()?.uri, dp(78))
                    addView(image, LinearLayout.LayoutParams(dp(78), dp(78)))
                    addView(column().apply {
                        setPadding(dp(12), 0, dp(3), 0)
                        addView(text(29f, bold = true).apply { text = artist.title; markHeading() })
                        addView(text(14f, MUTED).apply {
                            text = getString(R.string.track_count, artist.tracks.size)
                        })
                    }, LinearLayout.LayoutParams(0, -2, 1f))
                    addView(iconButton(Glyph.Play, R.string.play_artist, edge = 50, filled = true) { play(artist.tracks, 0) },
                        LinearLayout.LayoutParams(dp(50), dp(50)))
                }, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })
                addView(categoryTabs(listOf(Category.Tracks, Category.Albums), artistCategory) { artistCategory = it })
            })
        }
    }

    private fun albumHeader(album: Album) = column().apply {
        setPadding(dp(5), 0, dp(5), dp(8))
        val image = cover(18, 54)
        addView(image, LinearLayout.LayoutParams(dp(188), dp(188)).apply {
            gravity = Gravity.CENTER_HORIZONTAL
            bottomMargin = dp(14)
        })
        artwork.bind(image, album.tracks.firstOrNull()?.uri, dp(188))
        addView(text(32f, bold = true).apply { text = album.title; markHeading() })
        if (album.artist.isNotBlank()) addView(text(17f, MUTED).apply { text = album.artist })
        val detail = listOfNotNull(
            getString(R.string.album),
            album.year?.toString(),
            getString(R.string.track_count, album.tracks.size),
        ).joinToString(" · ")
        addView(text(14f, MUTED).apply { text = detail })
        addView(row().apply {
            addView(text(22f, bold = true).apply { setText(R.string.tracklist); markHeading() },
                LinearLayout.LayoutParams(0, -2, 1f))
            addView(iconButton(Glyph.Play, R.string.play_album, edge = 50, filled = true) { play(album.tracks, 0) },
                LinearLayout.LayoutParams(dp(50), dp(50)))
        }, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(6) })
    }

    private fun renderRows() {
        if (!::adapter.isInitialized || route == Route.NowPlaying) return
        if (route == Route.Lyrics) { renderLyrics(); return }
        val page = route
        trackContext = emptyList()
        val items = when (page) {
            Route.Library -> catalogRows(libraryCategory, "")
            Route.Search -> catalogRows(searchCategory, query)
            is Route.AlbumPage -> trackRows(catalog.albums.firstOrNull { it.key == page.key }?.tracks.orEmpty(), true)
            is Route.ArtistPage -> {
                val artist = catalog.artists.firstOrNull { it.key == page.key }
                if (artistCategory == Category.Albums) artist?.albums.orEmpty().map { Item.Release(it) }
                else trackRows(artist?.tracks.orEmpty())
            }
            Route.Queue -> queueRows()
            else -> emptyList()
        }
        adapter.update(items)
        val messageId = when {
            controllerFailed && page == Route.Queue -> R.string.playback_connection_error
            page == Route.Queue && items.isEmpty() -> R.string.queue_empty
            page == Route.Queue -> null
            libraryState == LoadState.Permission -> if (requestedPermission) R.string.permission_denied else R.string.permission_required
            libraryState == LoadState.Error -> R.string.library_error
            libraryState == LoadState.Loading && items.isEmpty() -> R.string.loading_library
            items.isEmpty() && page == Route.Search && query.isNotBlank() -> R.string.no_results
            items.isEmpty() && catalog.tracks.isEmpty() -> R.string.library_empty
            items.isEmpty() -> R.string.category_empty
            else -> null
        }
        val actionId = when {
            page == Route.Queue -> null
            libraryState == LoadState.Permission -> if (requestedPermission &&
                !shouldShowRequestPermissionRationale(LocalLibrary.readPermission())
            ) R.string.open_app_settings else R.string.allow_audio
            libraryState == LoadState.Error -> R.string.retry
            page == Route.Library && items.isEmpty() && libraryState == LoadState.Ready -> R.string.refresh
            else -> null
        }
        showStatus(messageId, actionId)
    }

    private fun showStatus(label: Int?, action: Int?) {
        message.show(label != null)
        if (label != null) message.setText(label)
        recovery.show(action != null)
        if (action != null) recovery.setText(action)
    }

    private fun catalogRows(category: Category, search: String): List<Item> = when (category) {
        Category.Tracks -> trackRows(catalog.tracksMatching(search))
        Category.Albums -> catalog.albumsMatching(search).map { Item.Release(it) }
        Category.Artists -> catalog.artistsMatching(search).map { Item.Performer(it) }
    }

    private fun trackRows(tracks: List<LocalTrack>, numbered: Boolean = false): List<Item> {
        trackContext = tracks
        val current = currentId()
        val enabled = controller?.isCommandAvailable(Player.COMMAND_CHANGE_MEDIA_ITEMS) == true
        return tracks.mapIndexed { index, track ->
            val id = track.uri.toString()
            Item.Track(track.title, track.artist, track.uri, durationText(track.durationMs), index, id,
                current == id, enabled, track, if (numbered) index + 1 else null)
        }
    }

    private fun queueRows(): List<Item> {
        val player = controller?.takeIf { it.isCommandAvailable(Player.COMMAND_GET_TIMELINE) } ?: return emptyList()
        val current = player.currentMediaItemIndex
        val enabled = player.isCommandAvailable(Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        return (current.coerceAtLeast(0) until player.mediaItemCount).map { index ->
            val item = player.getMediaItemAt(index)
            val metadata = item.mediaMetadata
            Item.Track(metadata.title?.toString() ?: getString(R.string.unknown_title),
                metadata.artist?.toString().orEmpty(), item.mediaId.localUri(),
                if (index == current) getString(R.string.current_item) else null,
                index, item.mediaId, index == current, enabled)
        }
    }

    private fun renderPlayback() {
        val player = controller
        val item = player?.takeIf { it.isCommandAvailable(Player.COMMAND_GET_CURRENT_MEDIA_ITEM) }?.currentMediaItem
        val metadata = player?.takeIf { item != null && it.isCommandAvailable(Player.COMMAND_GET_METADATA) }?.mediaMetadata
        val status = when {
            controllerFailed -> getString(R.string.playback_connection_error)
            player == null -> getString(R.string.connecting)
            player.playerError != null -> getString(R.string.playback_error)
            player.playbackState == Player.STATE_BUFFERING -> getString(R.string.buffering)
            else -> ""
        }
        panels.render(PlaybackUiState(
            metadata?.title?.takeIf(CharSequence::isNotBlank) ?: getString(if (item == null) R.string.now_empty else R.string.unknown_title),
            metadata?.artist?.toString().orEmpty(), item?.mediaId?.localUri(), item != null, status, controllerFailed,
            item != null && player?.isCommandAvailable(Player.COMMAND_PLAY_PAUSE) == true,
            item != null && player?.isCommandAvailable(Player.COMMAND_SEEK_TO_PREVIOUS) == true,
            item != null && player?.let { it.isCommandAvailable(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM) && it.hasNextMediaItem() } == true,
            !shouldPause(player),
        ))
        renderPosition()
    }

    private fun renderPosition() {
        val player = controller?.takeIf { it.isCommandAvailable(Player.COMMAND_GET_CURRENT_MEDIA_ITEM) }
        val position = player?.currentPosition?.coerceAtLeast(0) ?: 0L
        panels.position(position, player?.duration?.takeIf { it > 0 }, positionTarget() != null)
        if (route == Route.Lyrics && lyricsMediaId != null && lyricsMediaId == currentId()) {
            val next = activeLyricLine(lines, position)
            if (next != activeLine) {
                activeLine = next
                renderLyrics()
                if (next >= 0 && (next < list.firstVisiblePosition || next >= list.lastVisiblePosition)) {
                    list.setSelectionFromTop((next - 1).coerceAtLeast(0), dp(8))
                }
            }
        }
    }

    private fun positionTarget(): SeekTarget? {
        val player = controller ?: return null
        if (!player.isCommandAvailable(Player.COMMAND_GET_CURRENT_MEDIA_ITEM) ||
            !player.isCommandAvailable(Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM) ||
            !player.isCurrentMediaItemSeekable || player.duration <= 0
        ) return null
        val item = player.currentMediaItem ?: return null
        return SeekTarget(item.mediaId, player.currentMediaItemIndex, player.duration)
    }

    private fun currentId() = controller?.takeIf { it.isCommandAvailable(Player.COMMAND_GET_CURRENT_MEDIA_ITEM) }
        ?.currentMediaItem?.mediaId

    private fun play(tracks: List<LocalTrack>, index: Int) {
        if (!canReadAudio()) return
        val player = controller ?: return
        if (index !in tracks.indices || !player.isCommandAvailable(Player.COMMAND_CHANGE_MEDIA_ITEMS)) return
        player.setMediaItems(tracks.map(LocalTrack::asMediaItem), index, 0L)
        startPlayback(player)
    }

    private fun playRow(track: Item.Track) {
        val player = controller ?: return
        if (route == Route.Queue) {
            if (player.isCommandAvailable(Player.COMMAND_SEEK_TO_MEDIA_ITEM) &&
                player.isCommandAvailable(Player.COMMAND_GET_TIMELINE) &&
                track.index < player.mediaItemCount && player.getMediaItemAt(track.index).mediaId == track.id
            ) {
                player.seekToDefaultPosition(track.index)
                startPlayback(player)
            }
        } else if (trackContext.getOrNull(track.index)?.uri?.toString() == track.id) {
            play(trackContext, track.index)
        }
    }

    private fun shouldPause(player: Player?) = player != null && player.playWhenReady &&
        player.playbackState != Player.STATE_IDLE && player.playbackState != Player.STATE_ENDED

    private fun togglePlayback() {
        val player = controller?.takeIf { it.isCommandAvailable(Player.COMMAND_PLAY_PAUSE) } ?: return
        if (shouldPause(player)) player.pause() else startPlayback(player)
    }

    private fun startPlayback(player: Player) {
        if (player.playbackState == Player.STATE_IDLE && player.isCommandAvailable(Player.COMMAND_PREPARE)) player.prepare()
        if (player.playbackState == Player.STATE_ENDED && player.isCommandAvailable(Player.COMMAND_SEEK_TO_DEFAULT_POSITION)) {
            player.seekToDefaultPosition()
        }
        if (player.isCommandAvailable(Player.COMMAND_PLAY_PAUSE)) player.play()
    }

    @Suppress("DEPRECATION")
    private fun selectLyrics() {
        selectingLyricsFor = currentId() ?: return
        val picker = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            type = "*/*"
            addCategory(Intent.CATEGORY_OPENABLE)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        }
        try {
            startActivityForResult(picker, LYRICS_DOCUMENT)
        } catch (_: android.content.ActivityNotFoundException) {
            selectingLyricsFor = null
            lyricsState = LoadState.Error
            renderLyrics()
        }
    }

    private fun loadLyrics() {
        val id = currentId()
        if (id == lyricsMediaId && id != null) { renderLyrics(); return }
        val revision = ++lyricsRevision
        lyricsMediaId = id
        lines = emptyList()
        activeLine = -1
        lyricsState = if (id == null) LoadState.Ready else LoadState.Loading
        renderLyrics()
        if (id == null) return
        lyricsReader.submit {
            val result = runCatching { lyrics.source(id)?.let(lyrics::read).orEmpty() }
            handler.post {
                if (revision == lyricsRevision && lyricsMediaId == id) applyLyrics(result)
            }
        }
    }

    private fun applyLyrics(result: Result<List<LyricLine>>) {
        result.getOrNull()?.let { lines = it }
        lyricsState = if (result.isSuccess) LoadState.Ready else LoadState.Error
        activeLine = -1
        renderLyrics()
        renderPosition()
    }

    private fun renderLyrics() {
        if (route != Route.Lyrics || !::adapter.isInitialized) return
        adapter.update(lines.mapIndexed { index, lyric -> Item.Lyric(lyric, index == activeLine) })
        showStatus(when {
            currentId() == null -> R.string.now_empty
            lyricsState == LoadState.Error -> R.string.lyrics_error
            lyricsState == LoadState.Loading -> R.string.lyrics_loading
            lines.isEmpty() -> R.string.no_lyrics
            else -> null
        }, if (currentId() == null || lyricsState == LoadState.Loading) null
        else if (lines.isEmpty()) R.string.choose_lyrics else R.string.replace_lyrics)
    }

    private fun durationText(milliseconds: Long) =
        milliseconds.takeIf { it > 0 }?.let { DateUtils.formatElapsedTime(it / 1_000) }

    private fun TextView.markHeading() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) isAccessibilityHeading = true
    }

    private fun String.localUri(): Uri? = Uri.parse(this).takeIf { it.scheme == "content" }

    private enum class LoadState { Loading, Permission, Error, Ready }

    private sealed interface Route {
        data object Library : Route
        data object Search : Route
        data object NowPlaying : Route
        data object Queue : Route
        data object Lyrics : Route
        data class AlbumPage(val key: String) : Route
        data class ArtistPage(val key: String) : Route
    }

    private fun saveRoute(page: Route): String? = when (page) {
        Route.NowPlaying -> "now"
        Route.Queue -> "queue"
        Route.Lyrics -> "lyrics"
        is Route.AlbumPage -> "album:" + page.key
        is Route.ArtistPage -> "artist:" + page.key
        else -> null
    }

    private fun restoreRoute(key: String): Route? = when {
        key == "now" -> Route.NowPlaying
        key == "queue" -> Route.Queue
        key == "lyrics" -> Route.Lyrics
        key.startsWith("album:") -> Route.AlbumPage(key.removePrefix("album:"))
        key.startsWith("artist:") -> Route.ArtistPage(key.removePrefix("artist:"))
        else -> null
    }

    private data class SeekTarget(val id: String, val index: Int, val duration: Long) {
        fun at(progress: Int) = (duration.toDouble() * progress / SEEK_STEPS).toLong()
    }

    private sealed interface Item {
        data class Track(
            val title: String, val artist: String, val uri: Uri?, val detail: String?,
            val index: Int, val id: String, val current: Boolean, val playable: Boolean,
            val local: LocalTrack? = null, val number: Int? = null,
        ) : Item
        data class Release(val album: Album) : Item
        data class Performer(val artist: Artist) : Item
        data class Lyric(val line: LyricLine, val current: Boolean) : Item
    }

    private inner class CatalogAdapter : BaseAdapter() {
        private var items = emptyList<Item>()

        fun update(next: List<Item>) {
            if (items == next) return
            items = next
            notifyDataSetChanged()
        }

        override fun getCount() = items.size
        override fun getItem(position: Int) = items[position]
        override fun getItemId(position: Int) = position.toLong()
        override fun getViewTypeCount() = 2
        override fun getItemViewType(position: Int) = if (items[position] is Item.Lyric) 1 else 0

        override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
            val item = getItem(position)
            if (item is Item.Lyric) return lyricRow(item, convertView as? TextView)
            return (convertView as? CatalogRow ?: CatalogRow()).apply { bind(item) }
        }
    }

    private fun lyricRow(item: Item.Lyric, reused: TextView?): TextView {
        val line = reused ?: text(24f, bold = true).apply {
            background = ghostBackground()
            minimumHeight = dp(48)
            setPadding(dp(6), dp(10), dp(6), dp(10))
        }
        line.text = item.line.text
        line.setTextColor(if (item.current) COPPER else if (item.line.timestampMs != null) MUTED else INK)
        line.isSelected = item.current
        val timestamp = item.line.timestampMs
        line.setOnClickListener(if (timestamp != null) View.OnClickListener {
            val target = positionTarget()
            if (target != null && lyricsMediaId == target.id) controller?.seekTo(timestamp.coerceIn(0L, target.duration))
        } else null)
        line.isClickable = timestamp != null
        line.isFocusable = timestamp != null
        return line
    }

    private inner class CatalogRow : LinearLayout(this@MainActivity) {
        private val action = row()
        private val photo = cover(8, 24)
        private val number = text(14f, MUTED).apply { gravity = Gravity.CENTER }
        private val title = text(16f, bold = true)
        private val playing = ImageView(this@MainActivity).apply {
            setGlyph(Glyph.Active, COPPER)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        private val subtitle = text(14f, MUTED)
        private val detail = text(13f, MUTED)
        private val artworkEdge = dp(54)
        private val more = iconButton(Glyph.More, R.string.track_menu_symbol) {}

        init {
            orientation = VERTICAL
            val info = column().apply {
                setPadding(dp(11), dp(5), dp(5), dp(5))
                addView(row().apply {
                    addView(playing, LayoutParams(dp(15), dp(18)).apply { marginEnd = dp(6) })
                    addView(title, LayoutParams(0, -2, 1f))
                })
                addView(subtitle)
            }
            action.background = ghostBackground()
            action.minimumHeight = dp(64)
            action.setPadding(dp(4), dp(4), dp(4), dp(4))
            action.addView(photo, LayoutParams(artworkEdge, artworkEdge))
            action.addView(number, LayoutParams(dp(28), dp(48)))
            action.addView(info, LayoutParams(0, -2, 1f))
            action.addView(detail)
            number.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            info.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            detail.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
            val line = row()
            line.addView(action, LayoutParams(0, -2, 1f))
            line.addView(more, LayoutParams(dp(48), dp(48)))
            addView(line, LayoutParams(-1, -2))
            addView(View(this@MainActivity).apply { setBackgroundColor(RULE) }, LayoutParams(-1, dp(1)).apply {
                marginStart = dp(10)
                marginEnd = dp(2)
            })
        }

        fun bind(item: Item) {
            when (item) {
                is Item.Track -> {
                    val sub = if (item.number != null) "" else item.artist
                    bindContent(item.title, sub, item.uri, item.detail, item.number, item.current, item.playable) {
                        playRow(item)
                    }
                    val local = item.local
                    more.show(local != null && item.playable)
                    more.contentDescription = getString(R.string.track_actions, item.title)
                    more.setOnClickListener { anchor -> if (local != null) queueMenu(anchor, local) }
                }
                is Item.Release -> {
                    val album = item.album
                    val sub = listOfNotNull(album.artist.takeIf(String::isNotBlank), album.year?.toString()).joinToString(" · ")
                    bindContent(album.title, sub, album.tracks.firstOrNull()?.uri, null, null, false, true) {
                        push(Route.AlbumPage(album.key))
                    }
                    more.show(false)
                }
                is Item.Performer -> {
                    val artist = item.artist
                    val count = getString(R.string.track_count, artist.tracks.size)
                    bindContent(artist.title, count, artist.tracks.firstOrNull()?.uri, null, null, false, true) {
                        push(Route.ArtistPage(artist.key))
                    }
                    more.show(false)
                }
                is Item.Lyric -> Unit
            }
        }

        private fun bindContent(name: String, description: String, uri: Uri?, extra: String?, position: Int?,
                                current: Boolean, enabled: Boolean, click: () -> Unit) {
            title.text = name
            title.setTextColor(if (current) COPPER else INK)
            playing.show(current)
            subtitle.text = description
            subtitle.show(description.isNotEmpty())
            detail.text = extra
            detail.show(extra != null)
            photo.show(position == null)
            number.show(position != null)
            number.text = position?.let { trackNumberFormat.format(it) }.orEmpty()
            number.setTextColor(if (current) COPPER else MUTED)
            if (position == null) artwork.bind(photo, uri, artworkEdge) else artwork.bind(photo, null, artworkEdge)
            action.minimumHeight = dp(if (position == null) 64 else 48)
            action.contentDescription = listOfNotNull(
                if (current) getString(R.string.current_item) else null, name,
                description.takeIf(String::isNotBlank), extra?.takeUnless { it == getString(R.string.current_item) },
            ).joinToString(", ")
            action.isSelected = current
            action.setOnClickListener(if (enabled) View.OnClickListener { click() } else null)
            action.isClickable = enabled
            action.isFocusable = true
        }
    }

    private fun queueMenu(anchor: View, track: LocalTrack) {
        PopupMenu(this, anchor).apply {
            menu.add(R.string.add_to_queue)
            setOnMenuItemClickListener {
                if (!canReadAudio()) return@setOnMenuItemClickListener true
                val player = controller?.takeIf { it.isCommandAvailable(Player.COMMAND_CHANGE_MEDIA_ITEMS) }
                if (player != null) {
                    player.addMediaItem(track.asMediaItem())
                    Toast.makeText(this@MainActivity, R.string.added_to_queue, Toast.LENGTH_SHORT).show()
                }
                true
            }
            show()
        }
    }

    private companion object {
        const val AUDIO_PERMISSION = 1
        const val LYRICS_DOCUMENT = 2
    }
}
