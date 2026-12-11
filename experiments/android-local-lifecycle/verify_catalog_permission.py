import re
import subprocess
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
DEFAULT = (ROOT / 'android/app/src/main/java/io/github/starsinc1708/mediadeka'
           / 'MainActivity.kt')


def require(haystack, *parts):
    for part in parts:
        if part not in haystack:
            raise AssertionError(f'missing source invariant: {part!r}')


def section(src, first, end):
    start = src.index(first)
    return src[start:src.index(end, start)]


def ordered(src, *parts):
    offset = 0
    for part in parts:
        match = src.find(part, offset)
        if match < 0:
            raise AssertionError(f'missing ordered source invariant: {part!r}')
        offset = match + len(part)


def verify(src):
    render_route = section(src, 'private fun renderRoute()', 'private fun navButton(')
    render_rows = section(src, 'private fun renderRows()', 'private fun showStatus(')
    render_artist = section(src, 'private fun addBackHeader(', 'private fun albumHeader(')
    require(render_route, 'browser.removeAllViews()', 'list = ListView(this)', 'list.addHeaderView(albumHeader(it)',
            'addBackHeader(page)')
    require(render_rows, 'adapter.update(items)', 'LoadState.Permission ->')
    require(render_artist, 'if (page is Route.ArtistPage)', 'play(artist.tracks, 0)')
    if 'addHeaderView(' in render_rows or 'removeAllViews()' in render_rows:
        raise AssertionError('row-only render now owns headers; review the fixture')

    load = section(src, 'private fun loadLibrary()', 'private fun canReadAudio()')
    denied = section(load, 'if (!canReadAudio())', 'libraryState = LoadState.Loading')
    ordered(denied, 'catalog = LocalCatalog(emptyList())', 'libraryState = LoadState.Permission',
            'renderCatalogAfterScan()', 'return')
    returned = section(load, 'handler.post {', 'private fun renderCatalogAfterScan()')
    ordered(returned, 'if (!active || scanRevision != revision) return@post',
            'val permitted = canReadAudio()', 'catalog = result.getOrNull()?.takeIf { permitted }',
            'libraryState = when', 'renderCatalogAfterScan()')
    publication = section(load, 'private fun renderCatalogAfterScan()', '\n    }')
    require(publication, 'if (route is Route.AlbumPage || route is Route.ArtistPage) renderRoute()',
            'else renderRows()')

    replace = section(src, 'private fun play(tracks:', 'private fun playRow(')
    append = section(src, 'private fun queueMenu(', 'private companion object')
    ordered(replace, 'if (!canReadAudio()) return', 'player.setMediaItems(')
    ordered(append, 'if (!canReadAudio()) return@setOnMenuItemClickListener true', 'player.addMediaItem(')

    start = section(src, 'override fun onStart()', 'override fun onStop()')
    stop = section(src, 'override fun onStop()', 'override fun onDestroy()')
    detach = section(src, 'private fun disconnect()', 'private fun loadLibrary()')
    ordered(start, 'active = true', 'connect()', 'loadLibrary()')
    ordered(stop, 'active = false', 'scanRevision++', 'scan?.cancel(true)', 'disconnect()')
    require(detach, 'connection = null', 'MediaController.releaseFuture(pending)')
    for body in (denied, returned, publication, detach):
        if re.search(r'\b(clearMediaItems|setMediaItems|stop|pause)\(', body):
            raise AssertionError('permission/Activity refresh must not replace the MediaSession queue')


verify(DEFAULT.read_text())
sha = subprocess.check_output(['git', '-C', str(ROOT), 'rev-parse', '--short=8', 'HEAD'], text=True).strip()
print(f'{sha}: both MediaStore permission exits rebuild detail headers and gate new queue writes')
print('Static Kotlin source contract only; no APK, playback, runtime permission event or device.')
