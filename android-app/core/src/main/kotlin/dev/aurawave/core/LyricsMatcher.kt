package dev.aurawave.core

data class LyricCandidate(
    val title: String,
    val artist: String,
    val duration: Double,
    val syncedLyrics: String
)

object LyricsMatcher {
    private fun applyAliases(title: String): String =
        title.replace("đi chốn với anh", "Đưa Nhau Đi Trốn", ignoreCase = true)
            .replace("đi trốn với anh", "Đưa Nhau Đi Trốn", ignoreCase = true)
            .replace("đi chốn", "đi trốn", ignoreCase = true)
            .replace(Regex("""(?i)\bkẻ say tình\s+1\b"""), "Kẻ Say Tình")

    fun cleanQueryTitle(title: String): String {
        return applyAliases(title)
            .replace('\u2013', '-')
            .replace('\u2014', '-')
            .substringBefore(" | ")
            .substringBefore(" // ")
            .replace(Regex("""\([^)]*\)|\[[^]]*]"""), " ")
            .replace(Regex("""(?i)\b(ft\.?|feat\.?|featuring|cùng với)\b.*$"""), " ")
            .replace(Regex("""(?i)-\s*(skynote|nhạc trẻ|mới nhất|bài hát).*$"""), " ")
            .replace(Regex("""(?i)official (music video|audio|lyric video|mv)|\bmv\b"""), " ")
            .replace(Regex("""\s+"""), " ")
            .trim(' ', '-', '\'', '"')
    }

    fun cleanLeadArtist(artist: String): String {
        val raw = artist.split(',', ';', '&', '•')
            .firstOrNull()
            ?.replace(Regex("""(?i)\s+(và|ft\.?|feat\.?|x)\s+.*$"""), "")
            ?.replace(Regex("""(?i)\s*-\s*topic$"""), "")
            ?.replace(Regex("""(?i)\s*official$"""), "")
            ?.trim()
            .orEmpty()
        return if (raw.equals("YouTube Music", true) || raw.equals("Unknown Artist", true)) "" else raw
    }

    private fun coreTitle(title: String): String = TrackClassifier.fold(cleanQueryTitle(title))

    private fun artistMatches(trackArtist: String, candidateArtist: String): Boolean {
        val left = TrackClassifier.fold(cleanLeadArtist(trackArtist))
        val right = TrackClassifier.fold(cleanLeadArtist(candidateArtist))
        if (left.isBlank()) return true
        if (right.isBlank()) return false
        if (left == right) return true
        val leftPadded = " $left "
        val rightPadded = " $right "
        if (left.length >= 3 && rightPadded.contains(leftPadded)) return true
        if (right.length >= 3 && leftPadded.contains(rightPadded)) return true
        return false
    }

    fun best(track: Track, candidates: List<LyricCandidate>): LyricCandidate? {
        val title = coreTitle(track.title)
        if (title.isBlank()) return null
        return candidates.asSequence().filter {
            coreTitle(it.title) == title &&
                it.syncedLyrics.isNotBlank() &&
                artistMatches(track.artist, it.artist) &&
                (track.durationSec <= 20 || it.duration <= 20 || kotlin.math.abs(it.duration - track.durationSec) <= 12)
        }.minByOrNull {
            val durationDelta = if (track.durationSec > 20 && it.duration > 20) {
                kotlin.math.abs(it.duration - track.durationSec)
            } else 10.0
            val exactArtistBonus = if (TrackClassifier.fold(it.artist) == TrackClassifier.fold(track.artist)) 0.0 else 4.0
            durationDelta * 3.2 + exactArtistBonus + versionPenalty(track.title, it.title)
        }
    }

    private fun versionPenalty(a: String, b: String): Double {
        val left = TrackClassifier.fold(a).split(" ")
        val right = TrackClassifier.fold(b).split(" ")
        return listOf("chill", "remix", "lofi", "live", "acoustic", "skynote").count { (it in left) != (it in right) } * 25.0
    }
}
