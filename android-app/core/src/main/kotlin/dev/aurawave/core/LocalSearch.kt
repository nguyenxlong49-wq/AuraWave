package dev.aurawave.core

import java.text.Normalizer

object LocalSearch {
    private fun fold(text: String) = Normalizer.normalize(text.lowercase().replace('đ', 'd'), Normalizer.Form.NFD)
        .replace(Regex("\\p{M}+"), "")

    fun search(query: String, tracks: List<Track>): SearchSuggestionState {
        val q = fold(query.trim())
        if (q.isEmpty()) return SearchSuggestionState(query)
        val matches = tracks.filter {
            TrackClassifier.isOriginalCandidate(it.title, it.artist, it.album, it.durationSec) &&
                fold("${it.title} ${it.artist}").contains(q)
        }.distinctBy { it.videoId }
        return SearchSuggestionState(query, matches, matches.map { it.title }.distinct().take(5))
    }
}
