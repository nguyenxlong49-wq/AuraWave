package dev.aurawave.core

import kotlin.math.abs
import kotlin.math.max
import kotlin.math.pow

object LrcParser {
    private val stamp = Regex("""\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?]""")
    private val offsetTag = Regex("""(?i)^\[offset:\s*([+-]?\d+)\s*]$""")
    private val entityPattern = Regex("""&(?:#(\d+)|#x([0-9a-fA-F]+)|([a-zA-Z]+));""")
    private const val INTRO_SENTINEL_THRESHOLD_SEC = 4.5

    private val creditPrefixes = listOf(
        "作词", "作曲", "编曲", "制作人", "混音", "母带", "录音", "监制", "出品", "和声",
        "吉他", "弦乐", "词：", "曲：", "词 :", "曲 :", "OP:", "OP :", "SP:", "SP :"
    )

    private fun isCreditLine(text: String): Boolean {
        val t = text.trim()
        if (t.isEmpty()) return false
        if (creditPrefixes.any { t.startsWith(it) }) return true
        val lower = t.lowercase()
        return lower.startsWith("lyrics by:") ||
            lower.startsWith("composed by:") ||
            lower.startsWith("produced by:")
    }

    fun decodeEntities(raw: String): String {
        val cleaned = raw.replace("\uFFFD", "")
        if (!cleaned.contains('&')) return cleaned.trim()
        return entityPattern.replace(cleaned) { m ->
            val decNum = m.groupValues[1]
            val hexNum = m.groupValues[2]
            val named = m.groupValues[3]
            when {
                decNum.isNotEmpty() -> decNum.toIntOrNull()?.takeIf { it in 32..0x10FFFF }
                    ?.let { String(Character.toChars(it)) } ?: m.value
                hexNum.isNotEmpty() -> hexNum.toIntOrNull(16)?.takeIf { it in 32..0x10FFFF }
                    ?.let { String(Character.toChars(it)) } ?: m.value
                else -> when (named) {
                    "amp" -> "&"
                    "quot" -> "\""
                    "apos" -> "'"
                    "lt" -> "<"
                    "gt" -> ">"
                    "nbsp" -> " "
                    else -> m.value
                }
            }
        }.trim()
    }

    fun parse(text: String): List<LyricLine> {
        var globalOffsetSec = 0.0
        val out = ArrayList<LyricLine>()

        for (rawLine in text.lineSequence()) {
            val trimmed = rawLine.trim()
            val offMatch = offsetTag.matchEntire(trimmed)
            if (offMatch != null) {
                val ms = offMatch.groupValues[1].toDoubleOrNull() ?: 0.0
                globalOffsetSec = (ms / 1000.0).coerceIn(-30.0, 30.0)
                continue
            }

            val stamps = stamp.findAll(trimmed).toList()
            if (stamps.isEmpty()) continue
            val words = decodeEntities(trimmed.replace(stamp, ""))
            if (words.isEmpty() || isCreditLine(words)) continue

            for (match in stamps) {
                val minutes = match.groupValues[1].toDouble()
                val seconds = match.groupValues[2].toDouble()
                val fraction = match.groupValues[3]
                val decimal = if (fraction.isEmpty()) {
                    0.0
                } else {
                    fraction.toDouble() / 10.0.pow(fraction.length.toDouble())
                }
                val adjusted = max(0.0, minutes * 60.0 + seconds + decimal - globalOffsetSec)
                out.add(LyricLine(kotlin.math.round(adjusted * 1000.0) / 1000.0, words))
            }
        }
        return out.sortedBy { it.timeSec }
    }

    /**
     * Normalizes synced lines across all providers (`MPLYt`, NetEase, LRCLIB):
     * decodes HTML entities, removes credit lines, sorts monotonically, deduplicates,
     * and injects `0.0s -> "♪"` when vocal line 1 begins at `>= 4.5s`.
     */
    fun normalizeSyncedLines(rawLines: List<LyricLine>): List<LyricLine> {
        if (rawLines.isEmpty()) return emptyList()
        val sorted = rawLines.asSequence()
            .filter { it.timeSec.isFinite() }
            .mapNotNull { line ->
                val ts = kotlin.math.round(max(0.0, line.timeSec) * 1000.0) / 1000.0
                val txt = decodeEntities(line.text)
                if (isCreditLine(txt) || (txt.isEmpty() && ts < 0.5)) null
                else LyricLine(ts, txt)
            }
            .sortedBy { it.timeSec }
            .toList()

        if (sorted.isEmpty()) return emptyList()

        val deduped = ArrayList<LyricLine>(sorted.size + 1)
        for (line in sorted) {
            val prev = deduped.lastOrNull()
            if (prev != null && abs(prev.timeSec - line.timeSec) < 0.005 && prev.text == line.text) {
                continue
            }
            deduped.add(line)
        }

        val first = deduped.first()
        if (first.timeSec >= INTRO_SENTINEL_THRESHOLD_SEC && first.text != "♪" && first.text != "•••") {
            deduped.add(0, LyricLine(0.0, "♪"))
        }
        return deduped
    }
}
