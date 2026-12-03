package io.github.starsinc1708.mediadeka

import com.google.android.gms.cast.MediaStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CastPlaybackRouteTest {
    @Test
    fun waitsForTheAcknowledgedCurrentItemToBePaused() {
        assertEquals(CastLoadOutcome.WAITING, outcome(acknowledged = false))
        assertEquals(CastLoadOutcome.WAITING, outcome(itemMatches = false))
        assertEquals(CastLoadOutcome.WAITING, outcome(playerState = MediaStatus.PLAYER_STATE_BUFFERING))
        assertEquals(CastLoadOutcome.READY, outcome())
    }

    @Test
    fun failsIfTheReceiverStartsPlayingOrCannotHonorThePosition() {
        assertEquals(CastLoadOutcome.FAILED, outcome(playerState = MediaStatus.PLAYER_STATE_PLAYING))
        assertEquals(CastLoadOutcome.FAILED, outcome(receivedPositionMs = 0L))
        assertEquals(CastLoadOutcome.READY, outcome(receivedPositionMs = 22_000L))
        assertEquals(CastLoadOutcome.FAILED, outcome(receivedPositionMs = 22_001L))
    }

    @Test
    fun handlesReceiverErrorOnlyForTheCurrentLoad() {
        assertEquals(CastLoadOutcome.FAILED, outcome(
            playerState = MediaStatus.PLAYER_STATE_IDLE,
            idleReason = MediaStatus.IDLE_REASON_ERROR,
        ))
        assertEquals(CastLoadOutcome.WAITING, outcome(
            itemMatches = false,
            playerState = MediaStatus.PLAYER_STATE_IDLE,
            idleReason = MediaStatus.IDLE_REASON_ERROR,
        ))
    }

    @Test
    fun stopReplyCannotCancelTheNextLoadDuringRelayPreparation() {
        val requests = CastPlaybackRequests()
        val stop = requests.advance()
        assertTrue(requests.accepts(stop))

        val load = requests.advance()
        assertFalse(requests.accepts(stop))
        assertTrue(requests.accepts(load))

        requests.close()
        assertFalse(requests.accepts(load))
    }

    @Test
    fun returningToThePhoneKeepsThePositionExceptAfterConfirmedCompletion() {
        val snapshot = CastPlaybackSnapshot(emptyList(), 0, 20_000L, prepared = true, playing = false)
        assertEquals(20_000L, snapshot.phonePositionMs)
        assertEquals(20_000L, snapshot.copy(playing = true).phonePositionMs)
        assertEquals(0L, snapshot.copy(prepared = false, ended = true).phonePositionMs)
    }

    private fun outcome(
        acknowledged: Boolean = true,
        itemMatches: Boolean = true,
        playerState: Int = MediaStatus.PLAYER_STATE_PAUSED,
        idleReason: Int = MediaStatus.IDLE_REASON_NONE,
        receivedPositionMs: Long = 20_000L,
    ) = castLoadOutcome(acknowledged, itemMatches, playerState, idleReason, 20_000L, receivedPositionMs)
}
