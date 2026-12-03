package io.github.starsinc1708.mediadeka

import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.os.OperationCanceledException
import android.provider.MediaStore
import android.util.LruCache
import android.util.Size
import android.widget.ImageView
import java.io.IOException
import java.lang.ref.WeakReference
import java.util.WeakHashMap
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.FutureTask
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit

class LocalArtwork(context: Context) : AutoCloseable {
    private val appContext = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val worker = ThreadPoolExecutor(
        2,
        2,
        30L,
        TimeUnit.SECONDS,
        ArrayBlockingQueue(48),
    ).apply { allowCoreThreadTimeOut(true) }
    private val cache = object : LruCache<ArtworkKey, Bitmap>(12 * 1024 * 1024) {
        override fun sizeOf(key: ArtworkKey, value: Bitmap): Int = value.allocationByteCount
    }
    private val missing = LruCache<Uri, Boolean>(256)
    private val bindings = WeakHashMap<ImageView, Binding>()
    @Volatile
    private var closed = false

    fun bind(view: ImageView, audioUri: Uri?, targetPx: Int) {
        check(Looper.myLooper() == main.looper) { "Bind artwork on the main thread" }
        val key = audioUri
            ?.takeIf { !closed && it.scheme == ContentResolver.SCHEME_CONTENT && it.authority == MediaStore.AUTHORITY }
            ?.let { ArtworkKey(it, artworkSize(targetPx)) }
        val previous = bindings[view]
        if (previous != null && previous.key == key) return
        bindings.remove(view)?.let(::cancel)
        view.setImageDrawable(null)
        if (key == null) return

        val binding = Binding(key)
        bindings[view] = binding
        cache.get(key)?.let {
            view.setImageBitmap(it)
            return
        }
        if (missing.get(key.uri) == true) return

        val target = WeakReference(view)
        val task = FutureTask<Unit> {
            if (target.get() == null || binding.signal.isCanceled) return@FutureTask
            val bitmap = try {
                cache.get(key) ?: readArtwork(key, binding.signal)
            } catch (_: IOException) {
                return@FutureTask
            } catch (_: OperationCanceledException) {
                return@FutureTask
            } catch (_: IllegalArgumentException) {
                return@FutureTask
            } catch (_: SecurityException) {
                return@FutureTask
            }
            if (closed || binding.signal.isCanceled) return@FutureTask
            if (bitmap == null) {
                missing.put(key.uri, true)
                return@FutureTask
            }
            cache.put(key, bitmap)
            main.post {
                val image = target.get() ?: return@post
                if (!closed && bindings[image] === binding) image.setImageBitmap(bitmap)
            }
            Unit
        }
        binding.task = task
        try {
            worker.execute(task)
        } catch (_: RejectedExecutionException) {
            bindings.remove(view)
        }
    }

    override fun close() {
        check(Looper.myLooper() == main.looper) { "Close artwork on the main thread" }
        if (closed) return
        closed = true
        bindings.values.forEach(::cancel)
        bindings.clear()
        worker.shutdownNow()
        main.removeCallbacksAndMessages(null)
        cache.evictAll()
        missing.evictAll()
    }

    private fun cancel(binding: Binding) {
        binding.signal.cancel()
        binding.task?.let { task ->
            task.cancel(false)
            worker.remove(task)
        }
    }

    private fun readArtwork(key: ArtworkKey, signal: CancellationSignal): Bitmap? {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                val size = Size(key.edge, key.edge)
                return appContext.contentResolver.loadThumbnail(key.uri, size, signal)
            } catch (_: IOException) {
                signal.throwIfCanceled()
            } catch (_: IllegalArgumentException) {
                signal.throwIfCanceled()
            } catch (_: UnsupportedOperationException) {
                signal.throwIfCanceled()
            }
        }
        signal.throwIfCanceled()
        val retriever = MediaMetadataRetriever()
        val picture = try {
            retriever.setDataSource(appContext, key.uri)
            retriever.embeddedPicture
        } finally {
            retriever.release()
        } ?: return null
        signal.throwIfCanceled()
        if (picture.size > 8 * 1024 * 1024) return null

        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(picture, 0, picture.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0 || bounds.outWidth.toLong() * bounds.outHeight > 64_000_000L) {
            return null
        }
        val longest = maxOf(bounds.outWidth, bounds.outHeight).toLong()
        var sample = 1
        while ((longest + sample - 1) / sample > key.edge) sample *= 2
        signal.throwIfCanceled()
        val options = BitmapFactory.Options().apply {
            inSampleSize = sample
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }
        return BitmapFactory.decodeByteArray(picture, 0, picture.size, options)
    }

    private fun artworkSize(targetPx: Int): Int = when {
        targetPx <= 128 -> 128
        targetPx <= 256 -> 256
        targetPx <= 512 -> 512
        else -> 768
    }

    private data class ArtworkKey(val uri: Uri, val edge: Int)

    private class Binding(val key: ArtworkKey) {
        val signal = CancellationSignal()
        var task: FutureTask<Unit>? = null
    }
}
