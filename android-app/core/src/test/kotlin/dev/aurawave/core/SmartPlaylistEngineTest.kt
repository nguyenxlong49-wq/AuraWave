package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SmartPlaylistEngineTest {

    private fun track(id: String, artist: String) = Track(
        videoId = id,
        title = "Song $id",
        artist = artist,
        album = "Single",
        durationSec = 210,
        coverUrl = "",
        isCachedOffline = false,
        mediaUri = ""
    )

    @Test
    fun moodForHourCoversAllTimeBuckets() {
        assertEquals("time-morning", SmartPlaylistEngine.moodForHour(7).id)
        assertEquals("time-focus", SmartPlaylistEngine.moodForHour(15).id)
        assertEquals("time-evening", SmartPlaylistEngine.moodForHour(19).id)
        assertEquals("time-night", SmartPlaylistEngine.moodForHour(23).id)
        assertEquals("time-night", SmartPlaylistEngine.moodForHour(2).id)
    }

    @Test
    fun rankTopArtistsPrioritizesFavoritesOverRecent() {
        val vault = VaultSummary(
            favorites = listOf(track("1", "Đen Vâu, Min"), track("2", "Đen Vâu")),
            recent = listOf(track("3", "Vũ."), track("4", "YouTube Music"))
        )
        val top = SmartPlaylistEngine.rankTopArtists(vault)
        assertEquals("Đen Vâu", top.first())
        assertTrue(top.none { it.equals("YouTube Music", true) })
    }

    @Test
    fun pickDiverseSeedsSelectsDistinctLeadArtists() {
        val vault = VaultSummary(
            favorites = listOf(
                track("1", "Sơn Tùng M-TP"),
                track("2", "Sơn Tùng M-TP"),
                track("3", "HIEUTHUHAI")
            )
        )
        val seeds = SmartPlaylistEngine.pickDiverseSeeds(vault, emptyList(), limit = 2)
        assertEquals(2, seeds.size)
        assertEquals("1", seeds[0].videoId)
        assertEquals("3", seeds[1].videoId)
    }

    @Test
    fun dedupeTracksExcludesPlayedAndDuplicates() {
        val out = SmartPlaylistEngine.dedupeTracks(
            tracks = listOf(track("a", "A"), track("b", "B"), track("b", "B"), track("c", "C")),
            excludeIds = setOf("a"),
            limit = 10
        )
        assertEquals(listOf("b", "c"), out.map { it.videoId })
    }
}
