package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Test

class LrcParserTest {
    @Test fun handlesMultipleTimestampsAndFractions() {
        val lines = LrcParser.parse("[ar:Artist]\n[00:01.25][00:03.500]Xin chào")
        assertEquals(listOf(1.25, 3.5), lines.map { it.timeSec })
        assertEquals(listOf("Xin chào", "Xin chào"), lines.map { it.text })
    }

    @Test fun appliesOffsetDecodesEntitiesAndPrependsIntroSentinel() {
        val lines = LrcParser.parse("[offset:500]\n[00:10.50]A &amp; B &#39;Live&#39;\n[00:14.00]Line 2")
        assertEquals(listOf(10.0, 13.5), lines.map { it.timeSec })
        assertEquals(listOf("A & B 'Live'", "Line 2"), lines.map { it.text })

        val normalized = LrcParser.normalizeSyncedLines(lines)
        assertEquals(3, normalized.size)
        assertEquals(0.0, normalized[0].timeSec, 0.001)
        assertEquals("♪", normalized[0].text)
        assertEquals(10.0, normalized[1].timeSec, 0.001)
    }
}
