package io.github.starsinc1708.mediadeka.tv

import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import okhttp3.Dns
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.json.JSONException
import org.json.JSONObject
import java.io.IOException
import java.net.InetAddress
import java.net.Proxy
import java.net.UnknownHostException
import java.util.UUID
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

private const val MAX_PAGE_SIZE = 100
private const val MAX_RESPONSE_BYTES = 2L * 1024L * 1024L
private val JSON_TYPE = "application/json; charset=utf-8".toMediaType()
private val ITEM_ID = Regex("[0-9a-fA-F]{32}|[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")
private val HEADER_VALUE = Regex("[A-Za-z0-9._~+/-]+={0,2}")

class JellyfinSession internal constructor(
    internal val baseUrl: HttpUrl,
    val userId: String,
    val userName: String,
    internal val accessToken: String,
    internal val deviceId: String,
) {
    val serverUrl: String get() = baseUrl.toString()
    private val retired = AtomicBoolean()

    internal fun isActive(): Boolean = !retired.get()

    internal fun retire(): Boolean = retired.compareAndSet(false, true)
}

data class JellyfinTrack(
    val id: String,
    val title: String,
    val artist: String,
    val album: String,
    val durationMs: Long?,
)

data class JellyfinPage(
    val tracks: List<JellyfinTrack>,
    val consumed: Int,
    val hasMore: Boolean,
)

class JellyfinException internal constructor(
    message: String,
    val sessionExpired: Boolean = false,
) : IOException(message)

class JellyfinClient(context: Context) {
    private val version = appVersion(context.applicationContext)
    private val transport = OkHttpClient.Builder()
        .followRedirects(false)
        .followSslRedirects(false)
        .retryOnConnectionFailure(false)
        .connectTimeout(6, TimeUnit.SECONDS)
        .readTimeout(12, TimeUnit.SECONDS)
        .writeTimeout(8, TimeUnit.SECONDS)
        .build()
    private val localTransport = transport.newBuilder()
        .proxy(Proxy.NO_PROXY)
        .dns(object : Dns {
            override fun lookup(hostname: String): List<InetAddress> =
                Dns.SYSTEM.lookup(hostname).filter(::isLocalAddress).ifEmpty {
                    throw UnknownHostException("Jellyfin HTTP requires a local address")
                }
        })
        .build()
    private val apiTransport = transport.newBuilder().callTimeout(15, TimeUnit.SECONDS).build()
    private val localApiTransport = localTransport.newBuilder().callTimeout(15, TimeUnit.SECONDS).build()

    fun login(server: String, username: String, password: String): JellyfinSession {
        val base = parseJellyfinServer(server)
            ?: throw JellyfinException("Укажите адрес Jellyfin с HTTPS или HTTP для локального сервера.")
        val account = username.trim()
        if (account.isEmpty() || account.length > 256 || password.length > 1024) {
            throw JellyfinException("Проверьте имя пользователя и пароль Jellyfin.")
        }
        val deviceId = UUID.randomUUID().toString()
        val body = JSONObject().put("Username", account).put("Pw", password).toString().toRequestBody(JSON_TYPE)
        val request = request(base.endpoint("Users", "AuthenticateByName"), authorization(deviceId))
            .post(body)
            .build()
        val result = execute(request, login = true, read = ::readJson)
        val user = result.optJSONObject("User") ?: throw invalidResponse()
        val userId = user.text("Id") ?: throw invalidResponse()
        val userName = user.text("Name") ?: throw invalidResponse()
        val token = result.text("AccessToken") ?: throw invalidResponse()
        return createJellyfinSession(base, userId, userName, token, deviceId) ?: throw invalidResponse()
    }

    fun library(session: JellyfinSession, startIndex: Int = 0, limit: Int = MAX_PAGE_SIZE): JellyfinPage =
        items(session, null, startIndex, limit)

    fun search(
        session: JellyfinSession,
        query: String,
        startIndex: Int = 0,
        limit: Int = MAX_PAGE_SIZE,
    ): JellyfinPage {
        val term = query.trim()
        if (term.isEmpty()) return JellyfinPage(emptyList(), 0, false)
        if (term.length > 256) throw JellyfinException("Введите поисковый запрос длиной до 256 символов.")
        return items(session, term, startIndex, limit)
    }

    fun logout(session: JellyfinSession) {
        if (!session.retire()) return
        val request = request(session.baseUrl.endpoint("Sessions", "Logout"), authorization(session.deviceId, session.accessToken))
            .post(EMPTY_BODY)
            .build()
        try {
            execute(request) { Unit }
        } catch (_: JellyfinException) {
        }
    }

    fun streamUri(session: JellyfinSession, track: JellyfinTrack): Uri {
        if (!session.isActive() || !ITEM_ID.matches(track.id)) throw invalidStream()
        val stream = session.baseUrl.endpoint("Audio", track.id, "stream")
            .newBuilder()
            .addQueryParameter("static", "true")
            .build()
        return Uri.parse(stream.toString())
    }

    fun isStreamUri(session: JellyfinSession, uri: Uri): Boolean {
        val url = uri.toString().toHttpUrlOrNull() ?: return false
        return session.isActive() && matchesJellyfinStream(session.baseUrl, url)
    }

    fun streamingHttpClient(session: JellyfinSession, onUnauthorized: () -> Unit = {}): OkHttpClient =
        (if (session.baseUrl.isHttps) transport else localTransport).newBuilder()
            .addInterceptor { chain ->
                val request = chain.request()
                if (!session.isActive() || !matchesJellyfinStream(session.baseUrl, request.url)
                    || request.method !in STREAM_METHODS
                ) {
                    throw invalidStream()
                }
                val response = chain.proceed(
                    request.newBuilder()
                        .header("Authorization", authorization(session.deviceId, session.accessToken))
                        .build(),
                )
                if (response.code != 401) {
                    response
                } else {
                    response.close()
                    onUnauthorized()
                    response.newBuilder().body(ByteArray(0).toResponseBody()).build()
                }
            }
            .build()

    private fun items(session: JellyfinSession, search: String?, startIndex: Int, limit: Int): JellyfinPage {
        if (!session.isActive()) throw expiredSession()
        if (limit !in 1..MAX_PAGE_SIZE || startIndex !in 0..Int.MAX_VALUE - limit) {
            throw JellyfinException("Недопустимый диапазон медиатеки Jellyfin.")
        }
        val url = session.baseUrl.endpoint("Items").newBuilder()
            .addQueryParameter("userId", session.userId)
            .addQueryParameter("includeItemTypes", "Audio")
            .addQueryParameter("recursive", "true")
            .addQueryParameter("sortBy", "SortName")
            .addQueryParameter("startIndex", startIndex.toString())
            .addQueryParameter("limit", limit.toString())
        if (search != null) url.addQueryParameter("searchTerm", search)
        val request = request(url.build(), authorization(session.deviceId, session.accessToken)).build()
        val result = execute(request, read = ::readJson)
        val rows = result.optJSONArray("Items") ?: throw invalidResponse()
        val consumed = minOf(rows.length(), limit)
        val tracks = (0 until consumed)
            .mapNotNull { rows.optJSONObject(it)?.let(::parseTrack) }
            .distinctBy(JellyfinTrack::id)
        return JellyfinPage(
            tracks,
            consumed,
            rows.length() > limit || hasNextJellyfinPage(startIndex, consumed, limit, result.optLong("TotalRecordCount", -1)),
        )
    }

    private fun request(url: HttpUrl, authorization: String): Request.Builder = Request.Builder()
        .url(url)
        .header("Accept", "application/json")
        .header("Authorization", authorization)

    private fun authorization(deviceId: String, token: String? = null): String = buildString {
        append("MediaBrowser Client=\"Mediadeka TV\", Device=\"Android TV\", DeviceId=\"")
        append(deviceId)
        append("\", Version=\"")
        append(version)
        append('"')
        if (token != null) {
            append(", Token=\"")
            append(token)
            append('"')
        }
    }

    private fun <T> execute(request: Request, login: Boolean = false, read: (Response) -> T): T {
        val client = if (request.url.isHttps) apiTransport else localApiTransport
        try {
            return client.newCall(request).execute().use { response ->
                when (response.code) {
                    in 200..299 -> read(response)
                    in 300..399 -> throw JellyfinException("Сервер перенаправил запрос. Укажите конечный адрес Jellyfin.")
                    401 -> if (login) {
                        throw JellyfinException("Jellyfin отклонил имя пользователя или пароль.")
                    } else {
                        throw expiredSession()
                    }
                    403 -> throw JellyfinException("Jellyfin запретил доступ. Проверьте разрешения пользователя.")
                    else -> throw JellyfinException("Jellyfin вернул ошибку HTTP ${response.code}.")
                }
            }
        } catch (error: JellyfinException) {
            throw error
        } catch (_: JSONException) {
            throw invalidResponse()
        } catch (_: IOException) {
            throw JellyfinException("Не удалось связаться с Jellyfin. Проверьте адрес и подключение.")
        }
    }

    private companion object {
        val EMPTY_BODY: RequestBody = ByteArray(0).toRequestBody()
        val STREAM_METHODS = setOf("GET", "HEAD")
    }
}

internal fun hasNextJellyfinPage(startIndex: Int, consumed: Int, limit: Int, total: Long): Boolean {
    if (consumed == 0) return false
    val end = startIndex.toLong() + consumed
    return if (total >= end) total > end else consumed == limit
}

internal fun parseJellyfinServer(input: String): HttpUrl? {
    val address = input.trim()
    if (address.length !in 1..2048 || address.any { it <= ' ' || it == '\\' }) return null
    val base = address.toHttpUrlOrNull() ?: return null
    if (base.encodedUsername.isNotEmpty() || base.encodedPassword.isNotEmpty()
        || base.query != null || base.fragment != null || '@' in address.substringAfter("://").substringBefore('/')
    ) return null
    if (!base.isHttps && !isLocalHost(base.host)) return null
    return if (base.encodedPath.endsWith('/')) base else base.newBuilder().addPathSegment("").build()
}

internal fun createJellyfinSession(
    base: HttpUrl,
    userId: String,
    userName: String,
    token: String,
    deviceId: String,
): JellyfinSession? {
    if (!ITEM_ID.matches(userId) || userName.isBlank() || userName.length > 256
        || token.length !in 1..2048 || !HEADER_VALUE.matches(token)
        || deviceId.length !in 1..128 || !HEADER_VALUE.matches(deviceId)
    ) return null
    return JellyfinSession(base, userId, userName, token, deviceId)
}

private fun HttpUrl.endpoint(vararg segments: String): HttpUrl = newBuilder().apply {
    segments.forEach { addPathSegment(it) }
}.build()

internal fun matchesJellyfinStream(base: HttpUrl, url: HttpUrl): Boolean {
    if (base.scheme != url.scheme || base.host != url.host || base.port != url.port
        || url.encodedUsername.isNotEmpty() || url.encodedPassword.isNotEmpty() || url.fragment != null
        || url.querySize != 1 || url.queryParameter("static") != "true"
    ) return false
    val prefix = base.pathSegments.dropLast(1)
    val path = url.pathSegments
    return path.size == prefix.size + 3 && path.take(prefix.size) == prefix
        && path[prefix.size] == "Audio" && ITEM_ID.matches(path[prefix.size + 1])
        && path.last() == "stream"
}

private fun isLocalHost(host: String): Boolean {
    if (host == "localhost" || host.endsWith(".local")) return true
    if (':' !in host && host.any { it !in '0'..'9' && it != '.' }) return false
    return try {
        isLocalAddress(InetAddress.getByName(host))
    } catch (_: UnknownHostException) {
        false
    }
}

private fun isLocalAddress(address: InetAddress): Boolean {
    val bytes = address.address
    val first = bytes[0].toInt() and 0xff
    if (bytes.size == 16) return address.isLoopbackAddress || (first and 0xfe) == 0xfc
    val second = bytes[1].toInt() and 0xff
    return address.isLoopbackAddress || first == 10 || (first == 172 && second in 16..31)
        || (first == 192 && second == 168)
}

private fun readJson(response: Response): JSONObject {
    val body = response.body ?: throw invalidResponse()
    val source = body.source()
    if (body.contentLength() > MAX_RESPONSE_BYTES || source.request(MAX_RESPONSE_BYTES + 1)) {
        throw invalidResponse()
    }
    return JSONObject(source.readUtf8())
}

internal fun JSONObject.text(name: String): String? = (opt(name) as? String)?.takeIf(String::isNotBlank)

private fun parseTrack(row: JSONObject): JellyfinTrack? {
    if (row.text("Type") != "Audio") return null
    val id = row.text("Id")?.takeIf(ITEM_ID::matches) ?: return null
    val title = row.text("Name")?.take(512) ?: return null
    val artists = row.optJSONArray("Artists")
    val names = if (artists == null) emptyList() else (0 until minOf(artists.length(), 12))
        .mapNotNull { (artists.opt(it) as? String)?.takeIf(String::isNotBlank) }
    val artist = names.joinToString(", ").ifEmpty { row.text("AlbumArtist").orEmpty() }.take(512)
    val album = row.text("Album")?.take(512).orEmpty()
    val duration = row.optLong("RunTimeTicks").takeIf { it > 0 }?.div(10_000)
    return JellyfinTrack(id, title, artist, album, duration)
}

private fun appVersion(context: Context): String {
    val version = try {
        val manager = context.packageManager
        if (Build.VERSION.SDK_INT >= 33) {
            manager.getPackageInfo(context.packageName, PackageManager.PackageInfoFlags.of(0)).versionName
        } else {
            @Suppress("DEPRECATION")
            manager.getPackageInfo(context.packageName, 0).versionName
        }
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }
    return version?.takeIf { it.length in 1..32 && HEADER_VALUE.matches(it) } ?: "0.1"
}

private fun invalidResponse() = JellyfinException("Jellyfin вернул неполные или недопустимые данные.")

private fun expiredSession() = JellyfinException("Сеанс Jellyfin истёк. Войдите снова.", sessionExpired = true)

private fun invalidStream() = JellyfinException("Адрес потока не относится к текущему подключению Jellyfin.")
