package dev.aurawave.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.ConcurrentHashMap

enum class ChartKind(val id: String) {
    SPOTIFY_VN("spotify-vn"),
    SPOTIFY_GLOBAL("spotify-global"),
    YTMUSIC_VN("ytmusic-vn");

    companion object {
        fun fromId(raw: String?): ChartKind = when (raw?.trim()?.lowercase()) {
            "spotify-global", "global" -> SPOTIFY_GLOBAL
            "ytmusic-vn", "ytmusic", "youtube" -> YTMUSIC_VN
            else -> SPOTIFY_VN
        }
    }
}

data class RawSpotifyEntry(
    val rank: Int,
    val rankChange: String?,
    val spotifyTrackId: String?,
    val title: String,
    val artist: String,
    val primaryArtist: String,
    val durationSec: Int? = null,
    val dailyStreams: Long? = null,
    val totalStreams: Long? = null
)

/**
 * Fetches live Spotify Daily Streaming Charts (Vietnam & Global) with real daily/total stream
 * counts and resolves each track concurrently to its verified full-length playable YouTube Music ID.
 */
object SpotifyChartClient {
    private const val BROWSER_UA =
        "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36"
    private const val CACHE_TTL_MS = 45L * 60L * 1000L
    private const val SPOTIFY_VN_PLAYLIST = "37i9dQZEVXbLdGSmz6xilI"
    private const val SPOTIFY_GLOBAL_PLAYLIST = "37i9dQZEVXbMDoHDwVN2tF"
    private const val KWORB_VN_URL = "https://kworb.net/spotify/country/vn_daily.html"
    private const val KWORB_GLOBAL_URL = "https://kworb.net/spotify/country/global_daily.html"

    private data class CachedChart(val tracks: List<Track>, val createdAtMs: Long)
    private val cache = ConcurrentHashMap<ChartKind, CachedChart>()

    internal fun decodeHtmlEntities(raw: String): String {
        var s = raw
            .replace('\u00A0', ' ')
            .replace("&nbsp;", " ")
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&#39;", "'")
            .replace("&#x27;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
        s = Regex("&#(x?[0-9a-fA-F]{1,6});").replace(s) { m ->
            val token = m.groupValues[1]
            val code = if (token.startsWith("x", ignoreCase = true)) {
                token.substring(1).toIntOrNull(16)
            } else {
                token.toIntOrNull(10)
            }
            if (code != null && Character.isValidCodePoint(code)) String(Character.toChars(code)) else ""
        }
        return s.trim().replace(Regex("\\s+"), " ")
    }

    private fun stripTags(raw: String): String =
        decodeHtmlEntities(raw.replace(Regex("<[^>]+>"), ""))

    private fun parseStreamLong(raw: String): Long? {
        val clean = stripTags(raw).replace(",", "").replace(".", "").trim()
        if (clean.isEmpty() || clean.startsWith("-")) return null
        return clean.removePrefix("+").toLongOrNull()?.takeIf { it > 0L }
    }

    internal fun parseKworbDailyHtml(html: String, maxItems: Int = 22): List<RawSpotifyEntry> {
        val tbodyStart = html.indexOf("<tbody>")
        if (tbodyStart < 0) return emptyList()
        val afterStart = html.substring(tbodyStart + 7)
        val tbodyEnd = afterStart.indexOf("</tbody>")
        val tbody = if (tbodyEnd >= 0) afterStart.substring(0, tbodyEnd) else afterStart

        val rowRegex = Regex("<tr[^>]*>(.*?)</tr>", setOf(RegexOption.DOT_MATCHES_ALL, RegexOption.IGNORE_CASE))
        val cellRegex = Regex("<td[^>]*>(.*?)</td>", setOf(RegexOption.DOT_MATCHES_ALL, RegexOption.IGNORE_CASE))
        val trackLinkRegex = Regex("href=\"\\.\\./track/([^\"]+)\\.html\"[^>]*>(.*?)</a>", RegexOption.DOT_MATCHES_ALL)
        val artistLinkRegex = Regex("href=\"\\.\\./artist/[^\"]+\"[^>]*>(.*?)</a>", RegexOption.DOT_MATCHES_ALL)

        val entries = ArrayList<RawSpotifyEntry>(maxItems)
        for (rowMatch in rowRegex.findAll(tbody)) {
            if (entries.size >= maxItems) break
            val cells = cellRegex.findAll(rowMatch.groupValues[1]).map { it.groupValues[1] }.toList()
            if (cells.size < 7) continue

            val rank = stripTags(cells[0]).toIntOrNull() ?: continue
            val rankChange = stripTags(cells[1]).ifBlank { null }

            val trackMatch = trackLinkRegex.find(cells[2])
            val spotifyId = trackMatch?.groupValues?.get(1)?.trim()?.ifBlank { null }
            val title = trackMatch?.let { stripTags(it.groupValues[2]) }
                ?: stripTags(cells[2]).substringAfter(" - ", "").trim()
            if (title.isBlank()) continue

            val artists = artistLinkRegex.findAll(cells[2])
                .map { stripTags(it.groupValues[1]) }
                .filter { it.isNotBlank() }
                .toList()
            val primaryArtist = artists.firstOrNull() ?: "Spotify Charts"
            val artistDisplay = if (artists.isEmpty()) primaryArtist else artists.joinToString(", ")

            val dailyStreams = cells.getOrNull(6)?.let(::parseStreamLong)
            val totalStreams = cells.getOrNull(10)?.let(::parseStreamLong)

            entries.add(
                RawSpotifyEntry(
                    rank = rank,
                    rankChange = rankChange,
                    spotifyTrackId = spotifyId,
                    title = title,
                    artist = artistDisplay,
                    primaryArtist = primaryArtist,
                    durationSec = null,
                    dailyStreams = dailyStreams,
                    totalStreams = totalStreams
                )
            )
        }
        return entries
    }

    internal fun parseSpotifyEmbedHtml(html: String, maxItems: Int = 22): List<RawSpotifyEntry> {
        val match = Regex("<script[^>]*id=\"__NEXT_DATA__\"[^>]*>(.*?)</script>", RegexOption.DOT_MATCHES_ALL)
            .find(html) ?: return emptyList()
        return runCatching {
            val root = JSONObject(match.groupValues[1])
            val trackList = root.optJSONObject("props")
                ?.optJSONObject("pageProps")
                ?.optJSONObject("state")
                ?.optJSONObject("data")
                ?.optJSONObject("entity")
                ?.optJSONArray("trackList") ?: return emptyList()

            val out = ArrayList<RawSpotifyEntry>(minOf(maxItems, trackList.length()))
            for (i in 0 until minOf(maxItems, trackList.length())) {
                val obj = trackList.optJSONObject(i) ?: continue
                val title = decodeHtmlEntities(obj.optString("title", ""))
                if (title.isBlank()) continue
                val artist = decodeHtmlEntities(obj.optString("subtitle", "Spotify")).ifBlank { "Spotify" }
                val primary = artist.substringBefore(",").trim().ifBlank { artist }
                val uri = obj.optString("uri", "")
                val spotifyId = uri.removePrefix("spotify:track:").takeIf { it != uri && it.isNotBlank() }
                val durSec = (obj.optLong("duration", 0L) / 1000L).toInt().takeIf { it > 0 }
                out.add(
                    RawSpotifyEntry(
                        rank = i + 1,
                        rankChange = null,
                        spotifyTrackId = spotifyId,
                        title = title,
                        artist = artist,
                        primaryArtist = primary,
                        durationSec = durSec
                    )
                )
            }
            out
        }.getOrDefault(emptyList())
    }

    internal fun mergeKworbAndEmbed(
        kworb: List<RawSpotifyEntry>,
        embed: List<RawSpotifyEntry>
    ): List<RawSpotifyEntry> {
        if (kworb.isEmpty()) return embed
        if (embed.isEmpty()) return kworb
        val embedMap = embed.mapNotNull { e -> e.spotifyTrackId?.let { it to e } }.toMap()
        return kworb.map { k ->
            val em = k.spotifyTrackId?.let(embedMap::get)
            if (em != null) {
                k.copy(
                    artist = em.artist.ifBlank { k.artist },
                    durationSec = k.durationSec ?: em.durationSec
                )
            } else k
        }
    }

    private fun normToken(s: String): String =
        s.lowercase().replace(Regex("[^\\p{L}\\p{N}]+"), " ").trim()

    internal fun pickBestMatch(entry: RawSpotifyEntry, candidates: List<Track>): Track? {
        if (candidates.isEmpty()) return null
        val targetTitle = normToken(entry.title)
        val targetPrimary = normToken(entry.primaryArtist)
        val isSpotifyRemix = targetTitle.contains("remix") || targetTitle.contains("sped up")

        return candidates.maxByOrNull { cand ->
            val cTitle = normToken(cand.title)
            val cArtist = normToken(cand.artist)
            var score = 0
            if (cTitle == targetTitle) score += 65
            else if (targetTitle.isNotEmpty() && (cTitle.contains(targetTitle) || targetTitle.contains(cTitle))) {
                score += 40
            }
            if (targetPrimary.isNotEmpty() && (cArtist.contains(targetPrimary) || cTitle.contains(targetPrimary))) {
                score += 45
            }
            if (cand.isVerified) score += 20
            if (!isSpotifyRemix && (cTitle.contains("remix") || cTitle.contains("sped up") || cTitle.contains("karaoke"))) {
                score -= 80
            }
            val spDur = entry.durationSec
            if (spDur != null && cand.durationSec > 0) {
                val diff = kotlin.math.abs(cand.durationSec - spDur)
                when {
                    diff <= 8 -> score += 30
                    diff <= 20 -> score += 15
                    diff > 55 -> score -= 40
                }
            }
            score
        }
    }

    private fun fetchUtf8Url(url: String): String? = runCatching {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.requestMethod = "GET"
        conn.connectTimeout = 7000
        conn.readTimeout = 7000
        conn.setRequestProperty("User-Agent", BROWSER_UA)
        conn.setRequestProperty("Accept-Language", "vi-VN,vi;q=0.9,en-US;q=0.8")
        try {
            if (conn.responseCode !in 200..299) return null
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }.getOrNull()

    suspend fun fetchChart(kind: ChartKind, forceRefresh: Boolean = false): List<Track> =
        withContext(Dispatchers.IO) {
            val now = System.currentTimeMillis()
            if (!forceRefresh) {
                cache[kind]?.let { hit ->
                    if (now - hit.createdAtMs < CACHE_TTL_MS && hit.tracks.isNotEmpty()) {
                        return@withContext hit.tracks
                    }
                }
            }

            if (kind == ChartKind.YTMUSIC_VN) {
                val yt = YouTubeMusicClient.vietnamChart().mapIndexed { idx, t ->
                    t.copy(chartRank = idx + 1)
                }
                if (yt.isNotEmpty()) cache[kind] = CachedChart(yt, now)
                return@withContext yt
            }

            val (kworbUrl, playlistId) = when (kind) {
                ChartKind.SPOTIFY_VN -> KWORB_VN_URL to SPOTIFY_VN_PLAYLIST
                ChartKind.SPOTIFY_GLOBAL -> KWORB_GLOBAL_URL to SPOTIFY_GLOBAL_PLAYLIST
                ChartKind.YTMUSIC_VN -> return@withContext emptyList()
            }
            val embedUrl = "https://open.spotify.com/embed/playlist/$playlistId"

            val rawEntries = coroutineScope {
                val kwDeferred = async { fetchUtf8Url(kworbUrl)?.let { parseKworbDailyHtml(it, 24) }.orEmpty() }
                val emDeferred = async { fetchUtf8Url(embedUrl)?.let { parseSpotifyEmbedHtml(it, 24) }.orEmpty() }
                mergeKworbAndEmbed(kwDeferred.await(), emDeferred.await())
            }

            if (rawEntries.isEmpty()) {
                return@withContext YouTubeMusicClient.vietnamChart().mapIndexed { idx, t ->
                    t.copy(chartRank = idx + 1)
                }
            }

            val sem = Semaphore(6)
            val resolved = coroutineScope {
                rawEntries.map { entry ->
                    async {
                        sem.withPermit {
                            val candidates = YouTubeMusicClient.searchSongs("${entry.title} ${entry.primaryArtist}", 6)
                            val chosen = pickBestMatch(entry, candidates) ?: return@withPermit null
                            chosen.copy(
                                title = entry.title,
                                artist = entry.artist,
                                isVerified = chosen.isVerified || VerifiedMusicRegistry.isVerified(entry.artist, chosen.album),
                                chartRank = entry.rank,
                                rankChange = entry.rankChange,
                                dailyStreams = entry.dailyStreams,
                                totalStreams = entry.totalStreams
                            )
                        }
                    }
                }.awaitAll()
            }

            val seen = HashSet<String>()
            val deduped = ArrayList<Track>(20)
            for (item in resolved.filterNotNull()) {
                if (seen.add(item.videoId)) {
                    deduped.add(item)
                    if (deduped.size >= 20) break
                }
            }

            if (deduped.isNotEmpty()) {
                cache[kind] = CachedChart(deduped, now)
                deduped
            } else {
                YouTubeMusicClient.vietnamChart().mapIndexed { idx, t -> t.copy(chartRank = idx + 1) }
            }
        }
}
