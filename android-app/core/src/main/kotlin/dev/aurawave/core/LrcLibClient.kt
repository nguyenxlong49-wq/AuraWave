package dev.aurawave.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.concurrent.ConcurrentHashMap

/**
 * Fast, parallel, cached synced-lyrics resolver for Android:
 * - In-memory cache for 0ms repeat loads
 * - Races exact /api/get (fastest, duration-matched) + /api/search?track_name=... + /api/search?q=...
 * - Scores candidates tightly by duration delta so timestamps stay locked to the track's melody
 */
object LrcLibClient {
    private val cache = ConcurrentHashMap<String, List<LyricLine>>()

    fun getCached(videoId: String): List<LyricLine>? = cache[videoId]

    private fun fetchJson(urlStr: String): String {
        val conn = URL(urlStr).openConnection() as HttpURLConnection
        conn.connectTimeout = 4500
        conn.readTimeout = 4500
        conn.setRequestProperty("User-Agent", "AuraWave-Android/3.5 (https://github.com/nguyenxlong49-wq/AuraWave)")
        return try {
            if (conn.responseCode !in 200..299) return ""
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    private fun parseCandidate(item: JSONObject): LyricCandidate? {
        val synced = if (item.isNull("syncedLyrics")) "" else item.optString("syncedLyrics")
        if (synced.isBlank()) return null
        return LyricCandidate(
            title = item.optString("trackName"),
            artist = item.optString("artistName"),
            duration = item.optDouble("duration", 0.0),
            syncedLyrics = synced
        )
    }

    suspend fun find(track: Track): List<LyricLine> = withContext(Dispatchers.IO) {
        cache[track.videoId]?.let { return@withContext it }

        val cleanTitle = LyricsMatcher.cleanQueryTitle(track.title)
        val leadArtist = LyricsMatcher.cleanLeadArtist(track.artist)
        if (cleanTitle.isBlank()) return@withContext emptyList()

        val encTitle = URLEncoder.encode(cleanTitle, "UTF-8")
        val encArtist = URLEncoder.encode(leadArtist, "UTF-8")
        val encQ = URLEncoder.encode("$cleanTitle $leadArtist".trim(), "UTF-8")

        val allCandidates = coroutineScope {
            val exactJob = async {
                if (leadArtist.isBlank()) return@async emptyList()
                runCatching {
                    val durParam = if (track.durationSec > 20) "&duration=${track.durationSec}" else ""
                    val body = fetchJson("https://lrclib.net/api/get?track_name=$encTitle&artist_name=$encArtist$durParam")
                    if (body.isBlank()) emptyList()
                    else listOfNotNull(parseCandidate(JSONObject(body)))
                }.getOrDefault(emptyList())
            }
            val structuredJob = async {
                runCatching {
                    val artistPart = if (leadArtist.isNotBlank()) "&artist_name=$encArtist" else ""
                    val body = fetchJson("https://lrclib.net/api/search?track_name=$encTitle$artistPart")
                    if (body.isBlank()) return@runCatching emptyList()
                    val arr = JSONArray(body)
                    (0 until arr.length()).mapNotNull { arr.optJSONObject(it)?.let(::parseCandidate) }
                }.getOrDefault(emptyList())
            }
            val freeQueryJob = async {
                runCatching {
                    val body = fetchJson("https://lrclib.net/api/search?q=$encQ")
                    if (body.isBlank()) return@runCatching emptyList()
                    val arr = JSONArray(body)
                    (0 until arr.length()).mapNotNull { arr.optJSONObject(it)?.let(::parseCandidate) }
                }.getOrDefault(emptyList())
            }
            exactJob.await() + structuredJob.await() + freeQueryJob.await()
        }

        val best = LyricsMatcher.best(track, allCandidates)
        val parsed = best?.let { LrcParser.parse(it.syncedLyrics) }.orEmpty()
        cache[track.videoId] = parsed
        parsed
    }
}
