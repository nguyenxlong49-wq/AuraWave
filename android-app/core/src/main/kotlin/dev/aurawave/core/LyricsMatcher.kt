package dev.aurawave.core

data class LyricCandidate(
    val title: String, val artist: String, val duration: Double,
    val syncedLyrics: String
)

object LyricsMatcher {
    private fun coreTitle(title: String): String {
        val aliases = title.replace("đi chốn với anh", "Đưa Nhau Đi Trốn", ignoreCase = true)
            .replace("đi trốn với anh", "Đưa Nhau Đi Trốn", ignoreCase = true)
            .replace("đi chốn", "đi trốn", ignoreCase = true)
        return TrackClassifier.fold(
            aliases.substringBefore(" | ").substringBefore(" // ")
                .replace(Regex("""\([^)]*\)|\[[^]]*]"""), " ")
                .replace(Regex("""(?i)official (music video|audio|lyric video)|\bmv\b"""), " ")
        )
    }
    fun best(track: Track, candidates: List<LyricCandidate>): LyricCandidate? {
        val title = coreTitle(track.title)
        val artist = TrackClassifier.fold(track.artist)
        if (title.isBlank()) return null
        return candidates.asSequence().filter {
            coreTitle(it.title) == title && it.syncedLyrics.isNotBlank() &&
                (artist.isBlank() || TrackClassifier.fold(it.artist) == artist) &&
                (track.durationSec <= 20 || it.duration <= 20 || kotlin.math.abs(it.duration - track.durationSec) <= 35)
        }.minByOrNull {
            val duration = if (track.durationSec > 20 && it.duration > 20)
                kotlin.math.abs(it.duration - track.durationSec) else 15.0
            duration + versionPenalty(track.title, it.title)
        }
    }
    private fun versionPenalty(a: String, b: String): Double {
        val left = TrackClassifier.fold(a).split(" ")
        val right = TrackClassifier.fold(b).split(" ")
        return listOf("chill", "remix", "lofi", "live").count { (it in left) != (it in right) } * 25.0
    }
}
