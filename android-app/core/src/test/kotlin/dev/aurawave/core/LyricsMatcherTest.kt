package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class LyricsMatcherTest {
    private val track = Track("1", "Kẻ Say Tình", "Ca sĩ", "", 180, "", true, "file:///audio")
    @Test fun rejectsSequelsAndOtherArtists() {
        val sequel = LyricCandidate("Kẻ Say Tình 2", "Ca sĩ", 180.0, "[00:01]Text")
        val other = LyricCandidate("Kẻ Say Tình", "Người khác", 180.0, "[00:01]Text")
        assertNull(LyricsMatcher.best(track, listOf(sequel, other)))
    }
    @Test fun prefersClosestDuration() {
        val close = LyricCandidate("Kẻ Say Tình", "Ca sĩ", 181.0, "[00:01]Text")
        val far = close.copy(duration = 205.0)
        assertEquals(close, LyricsMatcher.best(track, listOf(far, close)))
    }
}
