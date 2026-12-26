package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Test

class LrcParserTest {
    @Test fun handlesMultipleTimestampsAndFractions() {
        val lines = LrcParser.parse("[ar:Artist]\n[00:01.25][00:03.500]Xin chào")
        assertEquals(listOf(1.25, 3.5), lines.map { it.timeSec })
        assertEquals(listOf("Xin chào", "Xin chào"), lines.map { it.text })
    }
}
