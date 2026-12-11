package io.github.starsinc1708.mediadeka.tv

import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class JellyfinClientTest {
    @Test
    fun keepsProxyPathAndLimitsCleartextToLocalAddresses() {
        assertEquals("https://media.example/jellyfin/", parseJellyfinServer("https://media.example/jellyfin").toString())
        assertNotNull(parseJellyfinServer("http://10.0.2.2:8096/jellyfin"))
        assertNotNull(parseJellyfinServer("http://jellyfin.local:8096"))
        assertNotNull(parseJellyfinServer("http://[fd00::2]:8096"))
        assertNull(parseJellyfinServer("http://media.example/jellyfin"))
        assertNull(parseJellyfinServer("http://8.8.8.8"))
        assertNull(parseJellyfinServer("https://user:secret@media.example"))
        assertNull(parseJellyfinServer("https://media.example/jellyfin?api_key=fixture"))
    }

    @Test
    fun acceptsOnlyTheBoundDirectAudioPath() {
        val base = parseJellyfinServer("https://media.example:8443/jellyfin")!!
        val stream = "https://media.example:8443/jellyfin/Audio/$audioId/stream?static=true"
        assertTrue(matchesJellyfinStream(base, stream.toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, stream.replace("media.example", "other.example").toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, stream.replace("8443", "443").toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, stream.replace("https", "http").toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, stream.replace("/jellyfin/", "/elsewhere/").toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, stream.replace("/Audio/", "/Items/").toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, "$stream&static=true".toHttpUrl()))
        assertFalse(matchesJellyfinStream(base, "$stream&api_key=fixture".toHttpUrl()))
    }

    @Test
    fun usesTheRawPageAndTrustsOnlyAConsistentTotal() {
        assertTrue(hasNextJellyfinPage(100, 100, 100, -1))
        assertTrue(hasNextJellyfinPage(100, 30, 100, 150))
        assertFalse(hasNextJellyfinPage(100, 100, 100, 200))
        assertTrue(hasNextJellyfinPage(100, 100, 100, 25))
        assertFalse(hasNextJellyfinPage(100, 30, 100, -1))
        assertFalse(hasNextJellyfinPage(100, 0, 100, 150))
    }

    @Test
    fun retriesTheFailedCatalogPageWithoutRestartingFromZero() {
        val retained = JellyfinTrack(audioId, "First page", "Fixture", "", null)
        val failedAppend = TvCatalogState(
            tracks = listOf(retained),
            error = "Offline fixture",
            hasMore = true,
        )
        val failedFirstPage = TvCatalogState(error = "Offline fixture")
        val failedAppendWithoutVisibleRows = failedAppend.copy(tracks = emptyList())
        val query = "same submitted query"

        assertEquals(TvAction.LoadNextLibrary, failedAppend.retryAction(false, query))
        assertEquals(TvAction.LoadNextSearch, failedAppend.retryAction(true, query))
        assertEquals(TvAction.LoadNextSearch, failedAppendWithoutVisibleRows.retryAction(true, query))
        assertEquals(TvAction.ReloadLibrary, failedFirstPage.retryAction(false, query))
        assertEquals(TvAction.Search(query), failedFirstPage.retryAction(true, query))
    }

    private companion object {
        const val audioId = "aa123456789012345678901234567890"
    }
}
