package dev.aurawave.core

object LrcParser {
    private val stamp = Regex("""\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?]""")
    fun parse(text: String): List<LyricLine> = text.lineSequence().flatMap { line ->
        val stamps = stamp.findAll(line).toList()
        val words = line.replace(stamp, "").trim()
        if (words.isEmpty()) emptySequence() else stamps.asSequence().map { match ->
            val minutes = match.groupValues[1].toDouble()
            val seconds = match.groupValues[2].toDouble()
            val fraction = match.groupValues[3]
            val decimal = if (fraction.isEmpty()) 0.0 else fraction.toDouble() / Math.pow(10.0, fraction.length.toDouble())
            LyricLine(minutes * 60 + seconds + decimal, words)
        }
    }.sortedBy { it.timeSec }.toList()
}
