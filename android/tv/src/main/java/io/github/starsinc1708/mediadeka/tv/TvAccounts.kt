package io.github.starsinc1708.mediadeka.tv

import android.content.Context
import android.os.Handler
import android.os.Looper
import java.util.concurrent.Executors

internal data class TvAccountState(
    val session: JellyfinSession? = null,
    val connecting: Boolean = false,
    val error: String? = null,
)

internal class TvAccounts private constructor(context: Context) {
    val client = JellyfinClient(context)

    private val store = JellyfinSessionStore(context)
    private val saveFailed = context.getString(R.string.tv_session_save_failed)
    private val clearFailed = context.getString(R.string.tv_session_clear_failed)
    private val signInFailed = context.getString(R.string.tv_sign_in_failed)
    private val sessionExpired = context.getString(R.string.tv_session_expired)
    private val worker = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())
    private val listeners = mutableSetOf<(TvAccountState) -> Unit>()
    private var restoringStarted = false

    @Volatile
    var state = TvAccountState()
        private set

    fun observe(listener: (TvAccountState) -> Unit) {
        listeners.add(listener)
        listener(state)
        if (!restoringStarted) {
            restoringStarted = true
            publish(TvAccountState(connecting = true))
            worker.execute {
                val restored = runCatching { store.load() }.getOrNull()
                main.post { publish(TvAccountState(session = restored)) }
            }
        }
    }

    fun remove(listener: (TvAccountState) -> Unit) {
        listeners.remove(listener)
    }

    fun connect(server: String, user: String, password: String) {
        if (state.connecting || state.session != null) return
        publish(TvAccountState(connecting = true))
        worker.execute {
            val result = runCatching {
                val session = client.login(server, user, password)
                try {
                    store.save(session)
                } catch (_: Exception) {
                    client.logout(session)
                    throw JellyfinException(saveFailed)
                }
                session
            }
            main.post {
                publish(result.fold(
                    onSuccess = { TvAccountState(session = it) },
                    onFailure = {
                        TvAccountState(error = (it as? JellyfinException)?.message
                            ?: signInFailed)
                    },
                ))
            }
        }
    }

    fun disconnect(expected: JellyfinSession, error: String? = null) {
        if (state.session !== expected) return
        publish(TvAccountState(connecting = true))
        worker.execute {
            val cleared = runCatching { store.clear() }.isSuccess
            main.post { publish(TvAccountState(error = if (cleared) error else clearFailed)) }
            client.logout(expected)
        }
    }

    fun expire(expected: JellyfinSession) {
        main.post { disconnect(expected, sessionExpired) }
    }

    private fun publish(snapshot: TvAccountState) {
        state = snapshot
        listeners.toList().forEach { it(snapshot) }
    }

    companion object {
        private var instance: TvAccounts? = null

        @Synchronized
        fun get(context: Context): TvAccounts = instance ?: TvAccounts(context.applicationContext).also {
            instance = it
        }
    }
}
