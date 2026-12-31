package dev.aurawave.core

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

enum class ChartKind(val id: String) {
    DOMESTIC("vn"),
    GLOBAL("global");

    companion object {
        fun fromId(raw: String?): ChartKind = when (raw?.trim()?.lowercase()) {
            "global", "spotify-global", "intl", "world" -> GLOBAL
            else -> DOMESTIC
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
 * Brand-neutral 100-track Daily Streaming Charts client (Domestic & Global):
 * - Returns up to 100 ranked tracks with real daily & cumulative stream counts in ~1.2s
 * - Eagerly resolves top tracks and continues resolving remaining ranks in background
 * - Lazily resolves any `sp_xxxxxxxx` virtual track ID on demand when played or downloaded
 */
object SpotifyChartClient {
    private const val BROWSER_UA =
        "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36"
    private const val CACHE_TTL_MS = 45L * 60L * 1000L
    private const val TARGET_COUNT = 100
    private const val EAGER_BATCH = 14
    private const val VN_PLAYLIST = "37i9dQZEVXbLdGSmz6xilI"
    private const val GLOBAL_PLAYLIST = "37i9dQZEVXbMDoHDwVN2tF"
    private const val KWORB_VN_URL = "https://kworb.net/spotify/country/vn_daily.html"
    private const val KWORB_GLOBAL_URL = "https://kworb.net/spotify/country/global_daily.html"
    private const val BASE62 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"

    private data class CachedChart(val entries: List<RawSpotifyEntry>, val createdAtMs: Long)
    private val cache = ConcurrentHashMap<ChartKind, CachedChart>()
    private val virtualEntries = ConcurrentHashMap<String, RawSpotifyEntry>()
    private val resolvedTracks = ConcurrentHashMap<String, Track>()
    private val bgScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val bgVnRunning = AtomicBoolean(false)
    private val bgGlobalRunning = AtomicBoolean(false)

    internal fun virtualChartVideoId(entry: RawSpotifyEntry): String {
        val seed = if (!entry.spotifyTrackId.isNullOrBlank()) {
            "sid:${entry.spotifyTrackId}"
        } else {
            "ta:${entry.title.lowercase()}|${entry.primaryArtist.lowercase()}"
        }
        var hash = -3750763034362895579L // 0xcbf29ce484222325 u64
        for (b in seed.toByteArray(Charsets.UTF_8)) {
            hash = hash xor (b.toLong() and 0xffL)
            hash *= 1099511628211L
        }
        val sb = StringBuilder(11).append("sp_")
        var n = hash ushr 1
        repeat(8) {
            sb.append(BASE62[(n % 62L).toInt()])
            n /= 62L
        }
        return sb.toString()
    }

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

    internal fun parseKworbDailyHtml(html: String, maxItems: Int = 105): List<RawSpotifyEntry> {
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
            val primaryArtist = artists.firstOrNull() ?: "Nghệ sĩ"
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

    internal fun parseSpotifyEmbedHtml(html: String, maxItems: Int = 100): List<RawSpotifyEntry> {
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
                val artist = decodeHtmlEntities(obj.optString("subtitle", "Nghệ sĩ")).ifBlank { "Nghệ sĩ" }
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
        val isRemixTarget = targetTitle.contains("remix") || targetTitle.contains("sped up")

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
            if (!isRemixTarget && (cTitle.contains("remix") || cTitle.contains("sped up") || cTitle.contains("karaoke"))) {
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
        conn.connectTimeout = 6500
        conn.readTimeout = 6500
        conn.setRequestProperty("User-Agent", BROWSER_UA)
        conn.setRequestProperty("Accept-Language", "vi-VN,vi;q=0.9,en-US;q=0.8")
        try {
            if (conn.responseCode !in 200..299) return null
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }.getOrNull()

    private fun resolveEntryBlocking(entry: RawSpotifyEntry): Track? {
        val virtId = virtualChartVideoId(entry)
        resolvedTracks[virtId]?.let { return it }
        val candidates = YouTubeMusicClient.searchSongsBlocking("${entry.title} ${entry.primaryArtist}", 6)
        val chosen = pickBestMatch(entry, candidates) ?: return null
        val enriched = chosen.copy(
            title = entry.title,
            artist = entry.artist,
            isVerified = chosen.isVerified || VerifiedMusicRegistry.isVerified(entry.artist, chosen.album),
            chartRank = entry.rank,
            rankChange = entry.rankChange,
            dailyStreams = entry.dailyStreams,
            totalStreams = entry.totalStreams
        )
        resolvedTracks[virtId] = enriched
        return enriched
    }

    fun resolveVirtualIdBlocking(virtualId: String): String? {
        if (!virtualId.startsWith("sp_") || virtualId.length != 11) return null
        resolvedTracks[virtualId]?.let { return it.videoId }
        val entry = virtualEntries[virtualId] ?: return null
        return resolveEntryBlocking(entry)?.videoId
    }

    private fun assembleChartList(entries: List<RawSpotifyEntry>): List<Track> {
        val seenRealIds = HashSet<String>()
        val out = ArrayList<Track>(minOf(TARGET_COUNT, entries.size))
        for (ent in entries) {
            val virtId = virtualChartVideoId(ent)
            val resolved = resolvedTracks[virtId]
            if (resolved != null) {
                if (!seenRealIds.add(resolved.videoId)) continue
                out.add(
                    resolved.copy(
                        chartRank = ent.rank,
                        rankChange = ent.rankChange,
                        dailyStreams = ent.dailyStreams,
                        totalStreams = ent.totalStreams
                    )
                )
            } else {
                out.add(
                    Track(
                        videoId = virtId,
                        title = ent.title,
                        artist = ent.artist,
                        album = "Bảng xếp hạng",
                        durationSec = ent.durationSec ?: 0,
                        coverUrl = "",
                        isCachedOffline = false,
                        mediaUri = "",
                        isVerified = VerifiedMusicRegistry.isVerified(ent.artist, ""),
                        chartRank = ent.rank,
                        rankChange = ent.rankChange,
                        dailyStreams = ent.dailyStreams,
                        totalStreams = ent.totalStreams
                    )
                )
            }
            if (out.size >= TARGET_COUNT) break
        }
        return out
    }

    private fun spawnBackgroundFullResolve(kind: ChartKind, entries: List<RawSpotifyEntry>) {
        val flag = if (kind == ChartKind.GLOBAL) bgGlobalRunning else bgVnRunning
        if (!flag.compareAndSet(false, true)) return
        bgScope.launch {
            try {
                val sem = Semaphore(4)
                entries.map { ent ->
                    async {
                        sem.withPermit {
                            if (!resolvedTracks.containsKey(virtualChartVideoId(ent))) {
                                resolveEntryBlocking(ent)
                            }
                        }
                    }
                }.awaitAll()
            } finally {
                flag.set(false)
            }
        }
    }

    suspend fun fetchChart(kind: ChartKind, forceRefresh: Boolean = false): List<Track> =
        withContext(Dispatchers.IO) {
            val now = System.currentTimeMillis()
            if (!forceRefresh) {
                cache[kind]?.let { hit ->
                    if (now - hit.createdAtMs < CACHE_TTL_MS && hit.entries.isNotEmpty()) {
                        return@withContext assembleChartList(hit.entries)
                    }
                }
            }

            val (kworbUrl, playlistId) = when (kind) {
                ChartKind.DOMESTIC -> KWORB_VN_URL to VN_PLAYLIST
                ChartKind.GLOBAL -> KWORB_GLOBAL_URL to GLOBAL_PLAYLIST
            }
            val embedUrl = "https://open.spotify.com/embed/playlist/$playlistId"

            val rawEntries = coroutineScope {
                val kwDeferred = async { fetchUtf8Url(kworbUrl)?.let { parseKworbDailyHtml(it, 108) }.orEmpty() }
                val emDeferred = async { fetchUtf8Url(embedUrl)?.let { parseSpotifyEmbedHtml(it, 100) }.orEmpty() }
                mergeKworbAndEmbed(kwDeferred.await(), emDeferred.await())
            }

            if (rawEntries.isEmpty()) {
                val fb = if (kind == ChartKind.DOMESTIC) {
                    YouTubeMusicClient.vietnamChart()
                } else {
                    YouTubeMusicClient.searchSongs("Top Global Pop Hits", 30)
                }
                return@withContext fb.mapIndexed { idx, t -> t.copy(chartRank = idx + 1) }
            }

            for (ent in rawEntries) {
                virtualEntries[virtualChartVideoId(ent)] = ent
            }

            val uncachedTop = rawEntries
                .filter { !resolvedTracks.containsKey(virtualChartVideoId(it)) }
                .take(EAGER_BATCH)

            if (uncachedTop.isNotEmpty()) {
                val sem = Semaphore(6)
                coroutineScope {
                    uncachedTop.map { entry ->
                        async { sem.withPermit { resolveEntryBlocking(entry) } }
                    }.awaitAll()
                }
            }

            cache[kind] = CachedChart(rawEntries, now)
            spawnBackgroundFullResolve(kind, rawEntries)
            assembleChartList(rawEntries)
        }
}
