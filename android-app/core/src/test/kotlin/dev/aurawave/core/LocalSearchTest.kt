package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Test

class LocalSearchTest {
    @Test fun vietnameseSingleCharacterSearch() {
        val track = Track("1", "Đêm", "Ca sĩ", "", 180, "", true, "content://audio/1")
        assertEquals(listOf(track), LocalSearch.search("đ", listOf(track)).tracks)
        assertEquals(listOf(track), LocalSearch.search("dem", listOf(track)).tracks)
        assertEquals(emptyList<Track>(), LocalSearch.search("", listOf(track)).tracks)
    }
}
