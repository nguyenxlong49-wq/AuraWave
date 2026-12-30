package dev.aurawave.core

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.StateFlow

data class Track(
    val videoId: String, val title: String, val artist: String, val album: String,
    val durationSec: Int, val coverUrl: String, val isCachedOffline: Boolean,
    val mediaUri: String, val isVerified: Boolean = false,
    val chartRank: Int? = null,
    val rankChange: String? = null,
    val dailyStreams: Long? = null,
    val totalStreams: Long? = null
)
data class LyricLine(val timeSec: Double, val text: String)
data class TasteSection(val title: String, val tracks: List<Track>)
data class SmartPlaylist(
    val id: String,
    val title: String,
    val subtitle: String,
    val badge: String,
    val accentHex: Long,
    val tracks: List<Track>
)
data class VaultSummary(val favorites: List<Track> = emptyList(), val offline: List<Track> = emptyList(), val recent: List<Track> = emptyList())
data class SearchSuggestionState(val query: String = "", val tracks: List<Track> = emptyList(), val keywords: List<String> = emptyList())
data class PlaybackState(
    val track: Track? = null,
    val playing: Boolean = false,
    val positionSec: Double = 0.0,
    val durationSec: Double = 0.0,
    val shuffle: Boolean = false,
    val repeatMode: Int = 0
)

interface AuraWaveController {
    val playback: StateFlow<PlaybackState>
    val library: StateFlow<VaultSummary>
    fun playTrack(track: Track, queue: List<Track>)
    fun togglePlay()
    fun seekTo(sec: Double)
    fun skipNext()
    fun skipPrev()
    fun toggleShuffle() {}
    fun cycleRepeat() {}
    fun instantSearch(query: String): Flow<SearchSuggestionState>
    fun downloadOffline(track: Track)
    fun deleteOffline(track: Track)
    fun toggleFavorite(track: Track)
}
