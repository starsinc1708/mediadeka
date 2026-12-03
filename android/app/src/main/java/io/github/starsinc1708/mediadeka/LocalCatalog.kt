package io.github.starsinc1708.mediadeka

import java.text.Normalizer
import java.util.Locale

internal enum class Category(val label: Int) {
    Tracks(R.string.tracks), Albums(R.string.albums), Artists(R.string.artists),
}

internal data class Album(
    val key: String,
    val title: String,
    val artist: String,
    val year: Int?,
    val tracks: List<LocalTrack>,
)

internal data class Artist(
    val key: String,
    val title: String,
    val tracks: List<LocalTrack>,
    val albums: List<Album>,
)

internal class LocalCatalog(val tracks: List<LocalTrack>) {
    val albums = tracks.filter { it.album.isNotBlank() }.groupBy { track ->
        val volume = track.uri.pathSegments.firstOrNull().orEmpty()
        track.albumId?.let { "$volume:$it" }
            ?: "album:" + searchable(track.album) + "|" + searchable(track.albumArtist.ifBlank { track.artist })
    }.map { (key, members) ->
        val first = members.first()
        val artist = members.map { it.albumArtist.ifBlank { it.artist } }
            .filter(String::isNotBlank).distinct().singleOrNull().orEmpty()
        val ordered = members.sortedWith(compareBy(
            { it.discNumber ?: 1 }, { it.trackNumber ?: Int.MAX_VALUE }, { searchable(it.title) },
        ))
        Album(key, first.album, artist, members.mapNotNull { it.year }.distinct().singleOrNull(), ordered)
    }.sortedBy { searchable(it.title) }

    private val artistAlbums = buildMap<String, MutableList<Album>> {
        for (album in albums) {
            for (key in album.tracks.map { searchable(it.artist) }.filter(String::isNotEmpty).distinct()) {
                getOrPut(key, ::mutableListOf).add(album)
            }
        }
    }

    val artists = tracks.filter { it.artist.isNotBlank() }.groupBy { searchable(it.artist) }
        .map { (key, members) ->
            Artist(key, members.first().artist, members, artistAlbums[key].orEmpty())
        }.sortedBy { it.key }

    private val tracksBySearch = tracks.map { it to searchable(listOf(it.title, it.artist, it.album).joinToString(" ")) }
    private val albumsBySearch = albums.map { it to searchable(it.title + " " + it.artist) }
    private val artistsBySearch = artists.map { it to it.key }

    fun tracksMatching(query: String) = matching(tracksBySearch, query)
    fun albumsMatching(query: String) = matching(albumsBySearch, query)
    fun artistsMatching(query: String) = matching(artistsBySearch, query)

    private fun <T> matching(index: List<Pair<T, String>>, query: String): List<T> {
        val words = searchable(query).split(Regex("\\s+")).filter(String::isNotBlank)
        return index.mapNotNull { (item, value) -> item.takeIf { words.all { value.contains(it) } } }
    }
}

private fun searchable(value: String): String = Normalizer.normalize(value.lowercase(Locale.ROOT), Normalizer.Form.NFD)
    .filter { Character.getType(it) != Character.NON_SPACING_MARK.toInt() }
