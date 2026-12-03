package io.github.starsinc1708.mediadeka.tv

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import org.json.JSONException
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileNotFoundException
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class JellyfinSessionStore(context: Context) {
    private val file = AtomicFile(File(context.applicationContext.noBackupFilesDir, "jellyfin-session"))

    fun load(): JellyfinSession? = synchronized(lock) {
        try {
            val saved = file.openRead().use { input ->
                val data = ByteArrayOutputStream()
                val chunk = ByteArray(1024)
                while (true) {
                    val count = input.read(chunk)
                    if (count < 0) break
                    if (data.size() + count > MAX_FILE_BYTES) throw invalidStorage()
                    data.write(chunk, 0, count)
                }
                data.toByteArray()
            }
            decode(saved).also { if (it == null) file.delete() }
        } catch (_: FileNotFoundException) {
            null
        } catch (_: GeneralSecurityException) {
            file.delete()
            null
        } catch (_: JSONException) {
            file.delete()
            null
        } catch (_: IOException) {
            file.delete()
            null
        }
    }

    fun save(session: JellyfinSession) = synchronized(lock) {
        if (!session.isActive()) throw invalidStorage()
        try {
            val document = JSONObject()
                .put("server", session.serverUrl)
                .put("user", session.userId)
                .put("name", session.userName)
                .put("token", session.accessToken)
                .put("device", session.deviceId)
                .toString()
                .encodeToByteArray()
            val cipher = Cipher.getInstance(CIPHER)
            cipher.init(Cipher.ENCRYPT_MODE, keyStore().let { readKey(it) ?: generateKey() })
            if (cipher.iv.size != IV_BYTES) throw invalidStorage()
            val saved = byteArrayOf(FORMAT_VERSION) + cipher.iv + cipher.doFinal(document)
            if (saved.size > MAX_FILE_BYTES) throw invalidStorage()
            val stream = file.startWrite()
            try {
                stream.write(saved)
                file.finishWrite(stream)
            } catch (error: IOException) {
                file.failWrite(stream)
                throw error
            }
        } catch (_: GeneralSecurityException) {
            throw invalidStorage()
        } catch (_: IOException) {
            throw invalidStorage()
        }
    }

    fun clear() = synchronized(lock) {
        file.delete()
        try {
            val keys = keyStore()
            keys.deleteEntry(KEY_ALIAS)
            if (file.baseFile.exists() || keys.containsAlias(KEY_ALIAS)) throw invalidStorage()
        } catch (_: GeneralSecurityException) {
            throw invalidStorage()
        } catch (_: IOException) {
            throw invalidStorage()
        }
    }

    private fun decode(saved: ByteArray): JellyfinSession? {
        if (saved.size < 1 + IV_BYTES + TAG_BITS / 8 || saved[0] != FORMAT_VERSION) return null
        val key = readKey(keyStore()) ?: return null
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, saved, 1, IV_BYTES))
        val document = JSONObject(cipher.doFinal(saved, 1 + IV_BYTES, saved.size - 1 - IV_BYTES).decodeToString())
        val server = document.text("server")?.let(::parseJellyfinServer) ?: return null
        return createJellyfinSession(
            server,
            document.text("user") ?: return null,
            document.text("name") ?: return null,
            document.text("token") ?: return null,
            document.text("device") ?: return null,
        )
    }

    private fun keyStore(): KeyStore = KeyStore.getInstance(ANDROID_KEY_STORE).apply { load(null) }

    private fun readKey(store: KeyStore): SecretKey? = store.getKey(KEY_ALIAS, null) as? SecretKey

    private fun generateKey(): SecretKey {
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEY_STORE)
        generator.init(
            KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private companion object {
        val lock = Any()
        const val ANDROID_KEY_STORE = "AndroidKeyStore"
        const val KEY_ALIAS = "io.github.starsinc1708.mediadeka.tv.jellyfin-session"
        const val CIPHER = "AES/GCM/NoPadding"
        const val FORMAT_VERSION: Byte = 1
        const val IV_BYTES = 12
        const val TAG_BITS = 128
        const val MAX_FILE_BYTES = 8192
    }
}

private fun invalidStorage() = JellyfinException("Не удалось сохранить или очистить сеанс Jellyfin на устройстве.")
