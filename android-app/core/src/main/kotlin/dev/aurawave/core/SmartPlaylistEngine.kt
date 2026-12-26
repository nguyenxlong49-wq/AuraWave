package dev.aurawave.core

import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import java.util.Calendar

data class TimeMoodBucket(
    val id: String,
    val title: String,
    val subtitle: String,
    val query: String,
    val accentHex: Long
)

/**
 * On-device Smart Playlist Recommendation Engine for AuraWave Android:
 * Generates 4 personalized playlists from encrypted Vault listening history,
 * favorite artists, YouTube Music collaborative radio (RDAMVM), and time of day.
 */
object SmartPlaylistEngine {

    fun moodForHour(hourOfDay: Int): TimeMoodBucket {
        return when (((hourOfDay % 24) + 24) % 24) {
            in 5..11 -> TimeMoodBucket(
                id = "time-morning",
                title = "Năng lượng buổi sáng",
                subtitle = "Khởi đầu ngày mới hứng khởi & giai điệu tươi sáng",
                query = "nhạc trẻ V-Pop vui tươi acoustic buổi sáng",
                accentHex = 0xFFF59E0BL
            )
            in 12..17 -> TimeMoodBucket(
                id = "time-focus",
                title = "Tập trung & Làm việc",
                subtitle = "Nhịp điệu nhẹ nhàng giúp học tập và làm việc hiệu quả",
                query = "lofi chill indie Việt tập trung làm việc",
                accentHex = 0xFF0EA5E9L
            )
            in 18..21 -> TimeMoodBucket(
                id = "time-evening",
                title = "Thư giãn buổi tối",
                subtitle = "Ballad, R&B và giai điệu sâu lắng sau ngày dài",
                query = "nhạc V-Pop ballad R&B thư giãn buổi tối",
                accentHex = 0xFF8B5CF6L
            )
            else -> TimeMoodBucket(
                id = "time-night",
                title = "Đêm khuya tự sự",
                subtitle = "Indie & Acoustic êm dịu cho những phút tĩnh lặng",
                query = "nhạc Indie Việt acoustic đêm khuya chill",
                accentHex = 0xFF6366F1L
            )
        }
    }

    fun rankTopArtists(vault: VaultSummary, limit: Int = 4): List<String> {
        val scores = linkedMapOf<String, Double>()
        val display = linkedMapOf<String, String>()

        fun addWeight(rawArtist: String, weight: Double) {
            rawArtist.split(',', ';', '&').forEach { part ->
                val clean = part.trim()
                if (clean.length < 2 ||
                    clean.equals("YouTube Music", true) ||
                    clean.equals("Unknown Artist", true)
                ) return@forEach
                val key = clean.lowercase()
                scores[key] = (scores[key] ?: 0.0) + weight
                display.putIfAbsent(key, clean)
            }
        }

        vault.favorites.take(15).forEach { addWeight(it.artist, 3.5) }
        vault.offline.take(12).forEach { addWeight(it.artist, 2.0) }
        vault.recent.take(15).forEach { addWeight(it.artist, 1.5) }

        return scores.entries
            .sortedByDescending { it.value }
            .take(limit)
            .mapNotNull { display[it.key] }
    }

    fun pickDiverseSeeds(vault: VaultSummary, chartFallback: List<Track>, limit: Int = 2): List<Track> {
        val pool = (vault.favorites + vault.recent + vault.offline).distinctBy { it.videoId }
        val chosen = mutableListOf<Track>()
        val usedArtists = mutableSetOf<String>()
        for (track in pool) {
            val lead = track.artist.split(',').firstOrNull()?.trim()?.lowercase().orEmpty()
            if (lead.isNotEmpty() && usedArtists.add(lead)) {
                chosen.add(track)
            }
            if (chosen.size >= limit) break
        }
        if (chosen.size < limit) {
            for (track in pool) {
                if (chosen.none { it.videoId == track.videoId }) {
                    chosen.add(track)
                }
                if (chosen.size >= limit) break
            }
        }
        if (chosen.isEmpty() && chartFallback.isNotEmpty()) {
            chosen.addAll(chartFallback.take(limit))
        }
        return chosen
    }

    fun dedupeTracks(
        tracks: List<Track>,
        excludeIds: Set<String> = emptySet(),
        limit: Int = 12
    ): List<Track> {
        val seen = mutableSetOf<String>()
        val out = mutableListOf<Track>()
        for (t in tracks) {
            if (t.videoId in excludeIds || !seen.add(t.videoId)) continue
            out.add(t)
            if (out.size >= limit) break
        }
        return out
    }

    suspend fun generate(
        vault: VaultSummary,
        chartFallback: List<Track>,
        hourOfDay: Int = Calendar.getInstance().get(Calendar.HOUR_OF_DAY)
    ): List<SmartPlaylist> = coroutineScope {
        val mood = moodForHour(hourOfDay)
        val topArtists = rankTopArtists(vault, 4)
        val seeds = pickDiverseSeeds(vault, chartFallback, 2)
        val playedIds = (vault.recent + vault.favorites).map { it.videoId }.toSet()
        val leadArtist = topArtists.firstOrNull().orEmpty()

        val radioJobs = seeds.map { seed ->
            async { YouTubeMusicClient.fetchRadioMix(seed.videoId, 12) }
        }
        val moodJob = async {
            val q = if (leadArtist.isNotBlank() && (hourOfDay >= 18 || hourOfDay < 5)) {
                "${mood.query} $leadArtist"
            } else {
                mood.query
            }
            YouTubeMusicClient.searchSongs(q, 14)
        }
        val spotlightJob = async {
            if (leadArtist.isNotBlank()) {
                YouTubeMusicClient.searchSongs("$leadArtist bài hát hay nhất", 14)
            } else {
                YouTubeMusicClient.searchSongs("nhạc trẻ V-Pop thịnh hành mới nhất", 14)
            }
        }
        val discoveryJob = async {
            val second = topArtists.getOrNull(1)
            val q = if (!second.isNullOrBlank()) {
                "$second nhạc chill hay nhất"
            } else {
                "nhạc Indie Acoustic Việt mới phát hành"
            }
            YouTubeMusicClient.searchSongs(q, 14)
        }

        val radioBatches = radioJobs.map { it.await() }
        val moodRaw = moodJob.await()
        val spotlightRaw = spotlightJob.await()
        val discoveryRaw = discoveryJob.await()

        // Interleave radio batches + spotlight for Daily Mix
        val dailyPool = mutableListOf<Track>()
        val maxLen = (radioBatches + listOf(spotlightRaw)).maxOfOrNull { it.size } ?: 0
        for (i in 0 until maxLen) {
            radioBatches.forEach { batch -> batch.getOrNull(i)?.let(dailyPool::add) }
            spotlightRaw.getOrNull(i)?.let(dailyPool::add)
        }
        val seedIds = seeds.map { it.videoId }.toSet()
        val dailyTracks = dedupeTracks(
            dailyPool.filterNot { it.videoId in playedIds } + dailyPool.filter { it.videoId in playedIds },
            excludeIds = seedIds,
            limit = 14
        ).ifEmpty { chartFallback.take(12) }

        val dailyIds = dailyTracks.map { it.videoId }.toSet()
        val moodTracks = dedupeTracks(moodRaw, emptySet(), 12)
        val spotlightTracks = dedupeTracks(spotlightRaw + radioBatches.firstOrNull().orEmpty(), emptySet(), 12)

        val discoveryPool = discoveryRaw + radioBatches.flatten()
        val discoveryTracks = dedupeTracks(discoveryPool, excludeIds = playedIds + seedIds, limit = 12)
            .ifEmpty { dedupeTracks(discoveryPool, excludeIds = dailyIds, limit = 12) }

        val playlists = mutableListOf<SmartPlaylist>()

        if (dailyTracks.isNotEmpty()) {
            val subtitle = if (topArtists.isNotEmpty()) {
                "${topArtists.take(3).joinToString(", ")} và nhiều nghệ sĩ tương tự"
            } else {
                "Tuyển chọn thông minh dành riêng cho bạn"
            }
            playlists += SmartPlaylist(
                id = "daily-mix",
                title = "Daily Mix Hợp Gu",
                subtitle = subtitle,
                badge = "Hợp gu #1",
                accentHex = 0xFF34D399L,
                tracks = dailyTracks
            )
        }

        if (moodTracks.isNotEmpty()) {
            playlists += SmartPlaylist(
                id = mood.id,
                title = mood.title,
                subtitle = mood.subtitle,
                badge = "Theo khung giờ",
                accentHex = mood.accentHex,
                tracks = moodTracks
            )
        }

        if (spotlightTracks.isNotEmpty()) {
            playlists += SmartPlaylist(
                id = "artist-spotlight",
                title = if (leadArtist.isNotBlank()) "Tương tự $leadArtist" else "V-Pop Đang Thịnh Hành",
                subtitle = if (leadArtist.isNotBlank()) {
                    "Giai điệu đồng điệu với $leadArtist"
                } else {
                    "Những ca khúc Việt được nghe nhiều nhất"
                },
                badge = if (leadArtist.isNotBlank()) "Nghệ sĩ yêu thích" else "Nổi bật",
                accentHex = 0xFFFB5870L,
                tracks = spotlightTracks
            )
        }

        if (discoveryTracks.isNotEmpty()) {
            playlists += SmartPlaylist(
                id = "discovery-fresh",
                title = "Khám Phá Bài Mới",
                subtitle = "Những ca khúc bạn chưa từng nghe nhưng rất hợp gu",
                badge = "Chưa từng nghe",
                accentHex = 0xFF818CF8L,
                tracks = discoveryTracks
            )
        }

        playlists
    }
}
