package io.github.starsinc1708.mediadeka

import org.junit.Assert.assertEquals
import org.junit.Test

class LocalLyricsTest {
    @Test
    fun lrcSortsRepeatedTimestampsAndHighlightsTheLastDueLine() {
        val lines = parseLocalLyrics("\uFEFF[offset:+125]\n[00:03.03][00:01.1]Первая\n[00:02.500]Вторая")

        assertEquals(listOf(1225L, 2625L, 3155L), lines.map { it.timestampMs })
        assertEquals(listOf("Первая", "Вторая", "Первая"), lines.map { it.text })
        assertEquals(-1, activeLyricLine(lines, 1224))
        assertEquals(0, activeLyricLine(lines, 1225))
        assertEquals(1, activeLyricLine(lines, 3000))
        assertEquals(2, activeLyricLine(lines, 3155))
    }

    @Test
    fun plainTextKeepsItsLinesWithoutInventingTimes() {
        val lines = parseLocalLyrics("\uFEFFПервая строка\n\nВторая строка")

        assertEquals(listOf(LyricLine("Первая строка", null), LyricLine("Вторая строка", null)), lines)
        assertEquals(-1, activeLyricLine(lines, 10_000))
        assertEquals(emptyList<LyricLine>(), parseLocalLyrics("  \n "))
    }
}
