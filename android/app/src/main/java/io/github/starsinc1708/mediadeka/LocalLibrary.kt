package io.github.starsinc1708.mediadeka

import android.Manifest
import android.content.ContentUris
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import java.util.Locale
import android.provider.MediaStore.Audio.Media as AudioMedia

data class LocalTrack(
    val uri: Uri,
    val title: String,
    val artist: String,
    val durationMs: Long,
    val album: String = "",
    val albumId: Long? = null,
    val year: Int? = null,
    val albumArtist: String = "",
    val trackNumber: Int? = null,
    val discNumber: Int? = null,
) {
    fun asMediaItem(): MediaItem = MediaItem.Builder()
        .setUri(uri)
        .setMediaId(uri.toString())
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(title)
                .setArtist(artist.takeIf(String::isNotEmpty))
                .setAlbumTitle(album.takeIf(String::isNotEmpty))
                .setAlbumArtist(albumArtist.takeIf(String::isNotEmpty))
                .setRecordingYear(year)
                .setTrackNumber(trackNumber)
                .setDiscNumber(discNumber)
                .build(),
        )
        .build()
}

object LocalLibrary {
    fun readPermission(): String = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        Manifest.permission.READ_MEDIA_AUDIO
    } else {
        Manifest.permission.READ_EXTERNAL_STORAGE
    }

    fun read(context: Context): List<LocalTrack> {
        if (context.checkSelfPermission(readPermission()) != PackageManager.PERMISSION_GRANTED) {
            throw SecurityException("Permission to read local audio was not granted")
        }
        val collection = AudioMedia.EXTERNAL_CONTENT_URI
        val projection = buildList {
            add(AudioMedia._ID)
            add(AudioMedia.TITLE)
            add(AudioMedia.ARTIST)
            add(AudioMedia.DISPLAY_NAME)
            add(AudioMedia.DURATION)
            add(AudioMedia.ALBUM)
            add(AudioMedia.ALBUM_ID)
            add(AudioMedia.YEAR)
            add(AudioMedia.TRACK)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                add(MediaStore.MediaColumns.VOLUME_NAME)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                add(MediaStore.MediaColumns.ALBUM_ARTIST)
            }
        }.toTypedArray()
        val tracks = context.contentResolver.query(
            collection,
            projection,
            "${AudioMedia.IS_MUSIC} != 0",
            null,
            null,
        )
            ?.use { cursor ->
                val idColumn = cursor.getColumnIndexOrThrow(AudioMedia._ID)
                val titleColumn = cursor.getColumnIndexOrThrow(AudioMedia.TITLE)
                val artistColumn = cursor.getColumnIndexOrThrow(AudioMedia.ARTIST)
                val nameColumn = cursor.getColumnIndexOrThrow(AudioMedia.DISPLAY_NAME)
                val durationColumn = cursor.getColumnIndexOrThrow(AudioMedia.DURATION)
                val albumColumn = cursor.getColumnIndexOrThrow(AudioMedia.ALBUM)
                val albumIdColumn = cursor.getColumnIndexOrThrow(AudioMedia.ALBUM_ID)
                val yearColumn = cursor.getColumnIndexOrThrow(AudioMedia.YEAR)
                val trackColumn = cursor.getColumnIndexOrThrow(AudioMedia.TRACK)
                val volumeColumn = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.VOLUME_NAME)
                } else {
                    -1
                }
                val albumArtistColumn = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    cursor.getColumnIndexOrThrow(MediaStore.MediaColumns.ALBUM_ARTIST)
                } else {
                    -1
                }
                buildList<LocalTrack> {
                    while (cursor.moveToNext()) {
                        val id = cursor.getLong(idColumn)
                        val volume: String? = if (volumeColumn >= 0) cursor.getString(volumeColumn) else null
                        val volumeUri = volume?.let { AudioMedia.getContentUri(it) } ?: collection
                        val albumArtist: String? = if (albumArtistColumn >= 0) cursor.getString(albumArtistColumn) else null
                        val encodedTrack = cursor.getInt(trackColumn).coerceAtLeast(0)
                        add(
                            LocalTrack(
                                uri = ContentUris.withAppendedId(volumeUri, id),
                                title = cursor.getString(titleColumn)
                                    ?.takeUnless { it.isBlank() || it == MediaStore.UNKNOWN_STRING }
                                    ?: cursor.getString(nameColumn).orEmpty().ifBlank { id.toString() },
                                artist = cursor.getString(artistColumn).orEmpty()
                                    .takeUnless { it == MediaStore.UNKNOWN_STRING }.orEmpty(),
                                durationMs = cursor.getLong(durationColumn).coerceAtLeast(0L),
                                album = cursor.getString(albumColumn).orEmpty()
                                    .takeUnless { it == MediaStore.UNKNOWN_STRING }.orEmpty(),
                                albumId = cursor.getLong(albumIdColumn).takeIf { it > 0L },
                                year = cursor.getInt(yearColumn).takeIf { it in 1..9999 },
                                albumArtist = albumArtist.orEmpty()
                                    .takeUnless { it == MediaStore.UNKNOWN_STRING }.orEmpty(),
                                trackNumber = (encodedTrack % 1000).takeIf { it > 0 },
                                discNumber = (encodedTrack / 1000).takeIf { it > 0 },
                            ),
                        )
                    }
                }
            } ?: error("MediaStore did not return an audio cursor")
        return tracks.sortedWith(
            compareBy(
                { it.title.lowercase(Locale.ROOT) },
                { it.artist.lowercase(Locale.ROOT) },
                { it.uri.toString() },
            ),
        )
    }
}
