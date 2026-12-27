package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class YouTubeMusicClientUriTest {
    @Test
    fun extractsExact11CharVideoIdFromAuraWaveTrackUriWithoutReturningHostWordTrack() {
        assertEquals(
            "5e7e_KZINA4",
            YouTubeMusicClient.extractAuraWaveVideoId("aurawave://track/5e7e_KZINA4")
        )
        assertEquals(
            "7u4g483WTzw",
            YouTubeMusicClient.extractAuraWaveVideoId("aurawave://7u4g483WTzw")
        )
        assertEquals(
            "-abc_DEF123",
            YouTubeMusicClient.extractAuraWaveVideoId("aurawave://track/-abc_DEF123?foo=1")
        )
        assertNull(YouTubeMusicClient.extractAuraWaveVideoId("https://youtube.com/watch?v=5e7e_KZINA4"))
        assertNull(YouTubeMusicClient.extractAuraWaveVideoId("aurawave://track/short"))
    }
}
