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
 * Multi-tier Millisecond-Synced Lyrics Resolver for Android:
 * 1. Exact `videoId`-bound `MPLYt_...` `timedLyricsData` (`ANDROID_MUSIC 7.27.52`, 0.00s intro drift!)
 * 2. NetEase Cloud Music duration-matched synced `.lrc`
 * 3. Tightened duration-matched LRCLIB parallel search
 */
object LrcLibClient {
    private const val ANDROID_MUSIC_UA =
        "com.google.android.apps.youtube.music/7.27.52 (Linux; U; Android 14) gzip"
    private val cache = ConcurrentHashMap<String, List<LyricLine>>()

    fun getCached(videoId: String): List<LyricLine>? = cache[videoId]

    private fun fetchJson(urlStr: String, extraHeaders: Map<String, String> = emptyMap()): String {
        val conn = URL(urlStr).openConnection() as HttpURLConnection
        conn.connectTimeout = 4500
        conn.readTimeout = 4500
        conn.setRequestProperty("User-Agent", "AuraWave-Android/3.6")
        for ((k, v) in extraHeaders) conn.setRequestProperty(k, v)
        return try {
            if (conn.responseCode !in 200..299) return ""
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    private fun postJson(urlStr: String, body: String, contentType: String, ua: String, referer: String? = null): String {
        val conn = URL(urlStr).openConnection() as HttpURLConnection
        conn.requestMethod = "POST"
        conn.doOutput = true
        conn.connectTimeout = 4800
        conn.readTimeout = 4800
        conn.setRequestProperty("User-Agent", ua)
        conn.setRequestProperty("Content-Type", contentType)
        if (referer != null) conn.setRequestProperty("Referer", referer)
        return try {
            conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            if (conn.responseCode !in 200..299) return ""
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    private fun findMplytBrowseId(node: Any?): String? {
        when (node) {
            is JSONObject -> {
                val bid = node.optString("browseId", "")
                if (bid.startsWith("MPLYt")) return bid
                val keys = node.keys()
                while (keys.hasNext()) {
                    findMplytBrowseId(node.opt(keys.next()))?.let { return it }
                }
            }
            is JSONArray -> {
                for (i in 0 until node.length()) {
                    findMplytBrowseId(node.opt(i))?.let { return it }
                }
            }
        }
        return null
    }

    private fun findTimedLyricsArray(node: Any?): JSONArray? {
        when (node) {
            is JSONObject -> {
                val arr = node.optJSONArray("timedLyricsData")
                if (arr != null && arr.length() > 0) return arr
                val keys = node.keys()
                while (keys.hasNext()) {
                    findTimedLyricsArray(node.opt(keys.next()))?.let { return it }
                }
            }
            is JSONArray -> {
                for (i in 0 until node.length()) {
                    findTimedLyricsArray(node.opt(i))?.let { return it }
                }
            }
        }
        return null
    }

    internal fun parseTimedLyricsJson(root: JSONObject): List<LyricLine> {
        val arr = findTimedLyricsArray(root) ?: return emptyList()
        val lines = ArrayList<LyricLine>(arr.length())
        for (i in 0 until arr.length()) {
            val item = arr.optJSONObject(i) ?: continue
            val text = item.optString("lyricLine", "").trim()
            val cue = item.optJSONObject("cueRange") ?: continue
            val startMs = cue.optString("startTimeMilliseconds", "").toDoubleOrNull()
                ?: cue.optDouble("startTimeMilliseconds", Double.NaN).takeIf { !it.isNaN() }
                ?: continue
            if (text.isEmpty() && startMs < 500.0) continue
            lines.add(LyricLine(startMs / 1000.0, text))
        }
        return if (lines.size >= 3) lines else emptyList()
    }

    private fun fetchExactVideoTimedLyrics(videoId: String): List<LyricLine> = runCatching {
        if (videoId.length != 11 || videoId.startsWith("sp_")) return emptyList()
        val nextReq = JSONObject()
            .put("videoId", videoId)
            .put(
                "context",
                JSONObject().put(
                    "client",
                    JSONObject()
                        .put("clientName", "WEB_REMIX")
                        .put("clientVersion", "1.20250212.01.00")
                        .put("hl", "vi")
                        .put("gl", "VN")
                )
            )
        val nextRaw = postJson(
            "https://music.youtube.com/youtubei/v1/next?prettyPrint=false",
            nextReq.toString(),
            "Mozilla/5.0",
            "application/json",
            "https://music.youtube.com/"
        )
        if (nextRaw.isBlank()) return emptyList()
        val mplyt = findMplytBrowseId(JSONObject(nextRaw)) ?: return emptyList()

        val browseReq = JSONObject()
            .put("browseId", mplyt)
            .put(
                "context",
                JSONObject().put(
                    "client",
                    JSONObject()
                        .put("clientName", "ANDROID_MUSIC")
                        .put("clientVersion", "7.27.52")
                        .put("androidSdkVersion", 34)
                        .put("osName", "Android")
                        .put("osVersion", "14")
                        .put("hl", "vi")
                        .put("gl", "VN")
                )
            )
        val browseRaw = postJson(
            "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false",
            browseReq.toString(),
            ANDROID_MUSIC_UA,
            "application/json"
        )
        if (browseRaw.isBlank()) return emptyList()
        parseTimedLyricsJson(JSONObject(browseRaw))
    }.getOrDefault(emptyList())

    private fun fetchNetEaseCandidates(cleanTitle: String, leadArtist: String): List<LyricCandidate> = runCatching {
        val q = "$cleanTitle $leadArtist".trim()
        val form = "s=${URLEncoder.encode(q, "UTF-8")}&type=1&offset=0&total=true&limit=5"
        val raw = postJson(
            "https://music.163.com/api/search/get",
            form,
            "application/x-www-form-urlencoded",
            "Mozilla/5.0",
            "https://music.163.com/"
        )
        if (raw.isBlank()) return emptyList()
        val songs = JSONObject(raw).optJSONObject("result")?.optJSONArray("songs") ?: return emptyList()
        val out = ArrayList<LyricCandidate>()
        for (i in 0 until minOf(4, songs.length())) {
            val sg = songs.optJSONObject(i) ?: continue
            val id = sg.optLong("id", 0L)
            if (id <= 0L) continue
            val name = sg.optString("name", "")
            val artistsArr = sg.optJSONArray("artists")
            val artistStr = if (artistsArr != null) {
                (0 until artistsArr.length()).mapNotNull { artistsArr.optJSONObject(it)?.optString("name") }
                    .joinToString(", ")
            } else ""
            val durSec = sg.optDouble("duration", 0.0) / 1000.0
            val lrcJson = fetchJson(
                "https://music.163.com/api/song/lyric?id=$id&lv=1&kv=1&tv=-1",
                mapOf("Referer" to "https://music.163.com/")
            )
            if (lrcJson.isBlank()) continue
            val synced = JSONObject(lrcJson).optJSONObject("lrc")?.optString("lyric").orEmpty()
            if (synced.contains("[0")) {
                out.add(LyricCandidate(name, artistStr, durSec, synced))
            }
        }
        out
    }.getOrDefault(emptyList())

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

        val effVideoId = if (track.videoId.startsWith("sp_")) {
            SpotifyChartClient.resolveVirtualIdBlocking(track.videoId) ?: track.videoId
        } else {
            track.videoId
        }

        val cleanTitle = LyricsMatcher.cleanQueryTitle(track.title)
        val leadArtist = LyricsMatcher.cleanLeadArtist(track.artist)

        val (exactTimed, netEaseCands, lrcCands) = coroutineScope {
            val ytmJob = async { fetchExactVideoTimedLyrics(effVideoId) }
            val neJob = async {
                if (cleanTitle.isBlank()) emptyList() else fetchNetEaseCandidates(cleanTitle, leadArtist)
            }
            val lrcJob = async {
                if (cleanTitle.isBlank()) return@async emptyList()
                val encTitle = URLEncoder.encode(cleanTitle, "UTF-8")
                val encArtist = URLEncoder.encode(leadArtist, "UTF-8")
                val encQ = URLEncoder.encode("$cleanTitle $leadArtist".trim(), "UTF-8")
                coroutineScope {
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
            }
            Triple(ytmJob.await(), neJob.await(), lrcJob.await())
        }

        if (exactTimed.isNotEmpty()) {
            cache[track.videoId] = exactTimed
            return@withContext exactTimed
        }

        val best = LyricsMatcher.best(track, netEaseCands)
            ?: LyricsMatcher.best(track, lrcCands)
        val parsed = best?.let { LrcParser.parse(it.syncedLyrics) }.orEmpty()
        if (parsed.isNotEmpty()) {
            cache[track.videoId] = parsed
        }
        parsed
    }
}
