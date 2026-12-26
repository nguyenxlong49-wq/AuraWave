package dev.aurawave.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL

/**
 * Full on-device YouTube Music client for Android:
 * - Vietnam Top 20 chart with high-res artwork & duration (with V-Pop fallback)
 * - 1-character instant suggestions & original-only song search
 * - Live-verified VISIONOS 0.1 + fresh visitorData full-track audio resolver (HTTP 200/206 full file)
 * - Direct full-track download to phone storage (Music/AuraWave + offline_audio)
 */
object YouTubeMusicClient {
    const val STREAM_USER_AGENT =
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15"

    @Volatile
    private var cachedVisitorData: String = ""

    @Volatile
    private var cachedVisitorAt: Long = 0L

    private fun postJson(
        endpoint: String,
        payload: JSONObject,
        userAgent: String = STREAM_USER_AGENT,
        extraHeaders: Map<String, String> = emptyMap()
    ): JSONObject {
        val conn = URL(endpoint).openConnection() as HttpURLConnection
        conn.requestMethod = "POST"
        conn.doOutput = true
        conn.connectTimeout = 10000
        conn.readTimeout = 12000
        conn.setRequestProperty("Content-Type", "application/json")
        conn.setRequestProperty("User-Agent", userAgent)
        extraHeaders.forEach { (k, v) -> if (v.isNotBlank()) conn.setRequestProperty(k, v) }
        return try {
            conn.outputStream.use { it.write(payload.toString().toByteArray(Charsets.UTF_8)) }
            val stream = if (conn.responseCode in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (body.isBlank()) JSONObject() else JSONObject(body)
        } finally {
            conn.disconnect()
        }
    }

    private fun webRemixContext(): JSONObject = JSONObject().put(
        "client",
        JSONObject()
            .put("clientName", "WEB_REMIX")
            .put("clientVersion", "1.20250212.01.00")
            .put("hl", "vi")
            .put("gl", "VN")
    )

    private fun fetchFreshVisitorData(): String {
        val now = System.currentTimeMillis()
        if (cachedVisitorData.isNotBlank() && now - cachedVisitorAt < 25 * 60 * 1000L) {
            return cachedVisitorData
        }
        val fresh = runCatching {
            val payload = JSONObject().put(
                "context",
                JSONObject().put(
                    "client",
                    JSONObject()
                        .put("clientName", "ANDROID_VR")
                        .put("clientVersion", "1.65.10")
                        .put("deviceMake", "Oculus")
                        .put("deviceModel", "Quest 3")
                        .put("androidSdkVersion", 32)
                        .put("osName", "Android")
                        .put("osVersion", "12L")
                        .put("hl", "en")
                        .put("gl", "VN")
                )
            )
            val resp = postJson(
                "https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false",
                payload,
                "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip"
            )
            resp.optJSONObject("responseContext")?.optString("visitorData").orEmpty()
        }.getOrDefault("")
        if (fresh.isNotBlank()) {
            cachedVisitorData = fresh
            cachedVisitorAt = now
        }
        return cachedVisitorData
    }

    private fun visit(value: Any?, accept: (JSONObject) -> Unit) {
        when (value) {
            is JSONObject -> {
                accept(value)
                val keys = value.keys()
                while (keys.hasNext()) visit(value.opt(keys.next()), accept)
            }
            is JSONArray -> for (i in 0 until value.length()) visit(value.opt(i), accept)
        }
    }

    private fun runsText(value: JSONObject?): String {
        val array = value?.optJSONArray("runs") ?: return ""
        return (0 until array.length()).joinToString("") { array.optJSONObject(it)?.optString("text").orEmpty() }
    }

    private fun extractThumbnail(item: JSONObject, videoId: String): String {
        val thumbs = item.optJSONObject("thumbnail")
            ?.optJSONObject("musicThumbnailRenderer")
            ?.optJSONObject("thumbnail")
            ?.optJSONArray("thumbnails")
        var bestUrl = ""
        if (thumbs != null && thumbs.length() > 0) {
            bestUrl = thumbs.optJSONObject(thumbs.length() - 1)?.optString("url").orEmpty()
        }
        if (bestUrl.isBlank()) return "https://i.ytimg.com/vi/$videoId/hqdefault.jpg"
        return bestUrl.replace(Regex("=w\\d+-h\\d+"), "=w512-h512")
    }

    private fun parseDurationSec(text: String): Int {
        val match = Regex("(\\d+):(\\d{2})(?::(\\d{2}))?").find(text) ?: return 0
        val p1 = match.groupValues[1].toIntOrNull() ?: 0
        val p2 = match.groupValues[2].toIntOrNull() ?: 0
        val p3 = match.groupValues[3].toIntOrNull()
        return if (p3 != null) p1 * 3600 + p2 * 60 + p3 else p1 * 60 + p2
    }

    private fun parseResponsiveTrack(obj: JSONObject): Track? {
        val item = obj.optJSONObject("musicResponsiveListItemRenderer") ?: return null
        val vid = item.optJSONObject("playlistItemData")?.optString("videoId")
            ?.takeIf { it.length == 11 }
            ?: item.optJSONObject("overlay")
                ?.optJSONObject("musicItemThumbnailOverlayRenderer")
                ?.optJSONObject("content")
                ?.optJSONObject("musicPlayButtonRenderer")
                ?.optJSONObject("playNavigationEndpoint")
                ?.optJSONObject("watchEndpoint")
                ?.optString("videoId")
                ?.takeIf { it.length == 11 }
            ?: return null

        val columns = item.optJSONArray("flexColumns") ?: return null
        fun colText(index: Int) = runsText(
            columns.optJSONObject(index)
                ?.optJSONObject("musicResponsiveListItemFlexColumnRenderer")
                ?.optJSONObject("text")
        )
        val title = colText(0).trim()
        if (title.isBlank()) return null
        val metaRaw = colText(1)
        val parts = metaRaw.split("•").map { it.trim() }.filter { it.isNotBlank() }
        val artist = parts.firstOrNull { !it.equals("Bài hát", true) && !it.equals("Song", true) && !it.contains(":") }
            ?: "YouTube Music"
        val album = parts.getOrNull(1)?.takeIf { !it.contains(":") }.orEmpty()
        val durationSec = parseDurationSec(metaRaw)
        if (!TrackClassifier.isOriginalCandidate(title, artist, album, durationSec)) return null
        val cover = extractThumbnail(item, vid)
        return Track(
            videoId = vid,
            title = title,
            artist = artist,
            album = album,
            durationSec = durationSec,
            coverUrl = cover,
            isCachedOffline = false,
            mediaUri = "",
            isVerified = VerifiedMusicRegistry.isVerified(artist, album)
        )
    }

    suspend fun vietnamChart(): List<Track> = withContext(Dispatchers.IO) {
        val chartTracks = runCatching {
            val chartPayload = JSONObject()
                .put("browseId", "FEmusic_charts")
                .put("context", webRemixContext())
                .put("formData", JSONObject().put("selectedValues", JSONArray().put("VN")))
            val chart = postJson("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false", chartPayload)
            var playlistId: String? = null
            visit(chart) { obj ->
                val item = obj.optJSONObject("musicTwoRowItemRenderer")
                val id = item?.optJSONObject("navigationEndpoint")
                    ?.optJSONObject("browseEndpoint")
                    ?.optString("browseId")
                if (playlistId == null && id?.startsWith("VL") == true) playlistId = id
            }
            val targetId = playlistId ?: return@runCatching emptyList()
            val listPayload = JSONObject().put("browseId", targetId).put("context", webRemixContext())
            val listJson = postJson("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false", listPayload)
            val results = linkedMapOf<String, Track>()
            visit(listJson) { obj ->
                if (results.size >= 20) return@visit
                val track = parseResponsiveTrack(obj) ?: return@visit
                if (!results.containsKey(track.videoId)) results[track.videoId] = track
            }
            results.values.toList()
        }.getOrDefault(emptyList())

        if (chartTracks.isNotEmpty()) chartTracks else searchSongs("nhạc trẻ V-Pop hot nhất", 20)
    }

    suspend fun suggestions(query: String): List<String> = suggestBundle(query).first

    /**
     * 1-character instant autocomplete returning BOTH clean keyword suggestions AND instant song cards
     * directly from YouTube Music's get_search_suggestions endpoint (~120ms), excluding AI/cover/medley/remix.
     */
    suspend fun suggestBundle(query: String): Pair<List<String>, List<Track>> = withContext(Dispatchers.IO) {
        if (query.isBlank()) return@withContext emptyList<String>() to emptyList()
        runCatching {
            val payload = JSONObject().put("input", query).put("context", webRemixContext())
            val json = postJson("https://music.youtube.com/youtubei/v1/music/get_search_suggestions?prettyPrint=false", payload)
            val keywords = linkedSetOf<String>()
            val songs = linkedMapOf<String, Track>()
            visit(json) { obj ->
                val sug = obj.optJSONObject("searchSuggestionRenderer")
                if (sug != null) {
                    val navQuery = sug.optJSONObject("navigationEndpoint")
                        ?.optJSONObject("searchEndpoint")
                        ?.optString("query")
                        .orEmpty()
                        .trim()
                    val text = navQuery.ifBlank { runsText(sug.optJSONObject("suggestion")).trim() }
                    if (text.isNotBlank() && TrackClassifier.isOriginalCandidate(text) && keywords.size < 6) {
                        keywords.add(text)
                    }
                    return@visit
                }
                if (songs.size < 6) {
                    val track = parseResponsiveTrack(obj)
                    if (track != null && !songs.containsKey(track.videoId)) {
                        songs[track.videoId] = track
                    }
                }
            }
            keywords.toList() to songs.values.toList()
        }.getOrDefault(emptyList<String>() to emptyList())
    }

    suspend fun searchSongs(query: String, limit: Int = 18): List<Track> = withContext(Dispatchers.IO) {
        if (query.isBlank()) return@withContext emptyList()
        runCatching {
            val payload = JSONObject()
                .put("query", query)
                .put("params", "EgWKAQIIAWoMEAMQBBAJEAoQBRAV")
                .put("context", webRemixContext())
            val json = postJson("https://music.youtube.com/youtubei/v1/search?prettyPrint=false", payload)
            val results = linkedMapOf<String, Track>()
            visit(json) { obj ->
                if (results.size >= limit) return@visit
                val track = parseResponsiveTrack(obj) ?: return@visit
                if (!results.containsKey(track.videoId)) results[track.videoId] = track
            }
            results.values.sortedByDescending { it.isVerified }
        }.getOrDefault(emptyList())
    }

    /**
     * Fetches YouTube Music Collaborative Radio Mix (RDAMVM<seedVideoId>) for smart playlist generation.
     */
    suspend fun fetchRadioMix(seedVideoId: String, limit: Int = 12): List<Track> = withContext(Dispatchers.IO) {
        if (seedVideoId.length != 11) return@withContext emptyList()
        runCatching {
            val payload = JSONObject()
                .put("videoId", seedVideoId)
                .put("playlistId", "RDAMVM$seedVideoId")
                .put("isAudioOnly", true)
                .put("context", webRemixContext())
            val json = postJson(
                "https://music.youtube.com/youtubei/v1/next?prettyPrint=false",
                payload,
                extraHeaders = mapOf(
                    "Origin" to "https://music.youtube.com",
                    "Referer" to "https://music.youtube.com/"
                )
            )
            val results = linkedMapOf<String, Track>()
            visit(json) { obj ->
                if (results.size >= limit) return@visit
                val p = obj.optJSONObject("playlistPanelVideoRenderer") ?: return@visit
                val vid = p.optString("videoId")
                if (vid.length != 11 || vid == seedVideoId || results.containsKey(vid)) return@visit
                val title = runsText(p.optJSONObject("title")).trim()
                if (title.isBlank()) return@visit
                val byline = runsText(p.optJSONObject("longBylineText"))
                    .ifBlank { runsText(p.optJSONObject("shortBylineText")) }
                val parts = byline.split("•").map { it.trim() }.filter { it.isNotBlank() }
                val artist = parts.firstOrNull().orEmpty().ifBlank { "YouTube Music" }
                val album = parts.getOrNull(1).orEmpty().ifBlank { "Radio Hợp Gu" }
                val durText = runsText(p.optJSONObject("lengthText"))
                val durSec = parseDurationSec(durText)
                if (durSec in 1..44) return@visit
                if (!TrackClassifier.isOriginalCandidate(title, artist, album, durSec)) return@visit
                val thumbs = p.optJSONObject("thumbnail")?.optJSONArray("thumbnails")
                val rawThumb = if (thumbs != null && thumbs.length() > 0) {
                    thumbs.optJSONObject(thumbs.length() - 1)?.optString("url").orEmpty()
                } else ""
                val cover = if (rawThumb.isBlank()) {
                    "https://i.ytimg.com/vi/$vid/hqdefault.jpg"
                } else {
                    rawThumb.replace(Regex("=w\\d+-h\\d+"), "=w512-h512")
                }
                results[vid] = Track(
                    videoId = vid,
                    title = title,
                    artist = artist,
                    album = album,
                    durationSec = durSec,
                    coverUrl = cover,
                    isCachedOffline = false,
                    mediaUri = "",
                    isVerified = VerifiedMusicRegistry.isVerified(artist, album)
                )
            }
            results.values.sortedByDescending { it.isVerified }
        }.getOrDefault(emptyList())
    }

    /**
     * Resolves a verified full-track audio URL using VISIONOS 0.1 + fresh visitorData
     * (returns HTTP 200/206 for the entire file from byte 0 to EOF with zero 403 block),
     * falling back to ANDROID / IOS if needed.
     */
    suspend fun resolveStreamUrl(videoId: String): String? = withContext(Dispatchers.IO) {
        if (videoId.length != 11) return@withContext null
        val visitorData = fetchFreshVisitorData()

        // Primary: VISIONOS 0.1 (live-verified HTTP 200 full file + HTTP 206 Range across entire track)
        val visionUrl = runCatching {
            val clientObj = JSONObject()
                .put("clientName", "VISIONOS")
                .put("clientVersion", "0.1")
                .put("osName", "visionOS")
                .put("osVersion", "1.0")
                .put("deviceMake", "Apple")
                .put("deviceModel", "RealityDevice14,1")
                .put("hl", "en")
                .put("gl", "VN")
            if (visitorData.isNotBlank()) clientObj.put("visitorData", visitorData)
            val payload = JSONObject()
                .put("videoId", videoId)
                .put("contentCheckOk", true)
                .put("racyCheckOk", true)
                .put("context", JSONObject().put("client", clientObj))
            val resp = postJson(
                "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
                payload,
                STREAM_USER_AGENT,
                mapOf(
                    "X-YouTube-Client-Name" to "101",
                    "X-YouTube-Client-Version" to "0.1",
                    "X-Goog-Visitor-Id" to visitorData,
                    "Origin" to "https://www.youtube.com"
                )
            )
            pickBestAudioUrl(resp)
        }.getOrNull()
        if (!visionUrl.isNullOrBlank()) return@withContext visionUrl

        // Fallback: IOS 20.10.4
        runCatching {
            val clientObj = JSONObject()
                .put("clientName", "IOS")
                .put("clientVersion", "20.10.4")
                .put("deviceMake", "Apple")
                .put("deviceModel", "iPhone16,2")
                .put("osName", "iPhone")
                .put("osVersion", "18.3.2.22D82")
                .put("hl", "en")
                .put("gl", "VN")
            if (visitorData.isNotBlank()) clientObj.put("visitorData", visitorData)
            val payload = JSONObject()
                .put("videoId", videoId)
                .put("contentCheckOk", true)
                .put("racyCheckOk", true)
                .put("context", JSONObject().put("client", clientObj))
            val resp = postJson(
                "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
                payload,
                "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
                mapOf(
                    "X-YouTube-Client-Name" to "5",
                    "X-YouTube-Client-Version" to "20.10.4",
                    "X-Goog-Visitor-Id" to visitorData
                )
            )
            pickBestAudioUrl(resp)
        }.getOrNull()
    }

    private fun pickBestAudioUrl(resp: JSONObject): String? {
        val sd = resp.optJSONObject("streamingData") ?: return null
        val adaptive = sd.optJSONArray("adaptiveFormats")
        var itag140: String? = null
        var bestM4a: Pair<Int, String>? = null
        var bestAnyAudio: Pair<Int, String>? = null
        if (adaptive != null) {
            for (i in 0 until adaptive.length()) {
                val fmt = adaptive.optJSONObject(i) ?: continue
                val url = fmt.optString("url")
                if (url.isBlank() || url.contains(".m3u8")) continue
                val mime = fmt.optString("mimeType")
                val itag = fmt.optInt("itag", 0)
                val bitrate = fmt.optInt("bitrate", 0)
                if (itag == 140) itag140 = url
                if (mime.startsWith("audio/mp4")) {
                    if (bestM4a == null || bitrate > bestM4a.first) bestM4a = bitrate to url
                } else if (mime.startsWith("audio/")) {
                    if (bestAnyAudio == null || bitrate > bestAnyAudio.first) bestAnyAudio = bitrate to url
                }
            }
        }
        if (!itag140.isNullOrBlank()) return itag140
        if (bestM4a != null) return bestM4a.second
        if (bestAnyAudio != null) return bestAnyAudio.second

        val formats = sd.optJSONArray("formats") ?: return null
        for (i in 0 until formats.length()) {
            val url = formats.optJSONObject(i)?.optString("url").orEmpty()
            if (url.isNotBlank()) return url
        }
        return null
    }

    suspend fun downloadAudioToFile(videoId: String, destFile: File): Boolean = withContext(Dispatchers.IO) {
        val streamUrl = resolveStreamUrl(videoId) ?: return@withContext false
        destFile.parentFile?.mkdirs()
        val part = File(destFile.parentFile, "${destFile.name}.part")
        runCatching {
            val conn = URL(streamUrl).openConnection() as HttpURLConnection
            conn.connectTimeout = 12000
            conn.readTimeout = 30000
            conn.setRequestProperty("User-Agent", STREAM_USER_AGENT)
            conn.setRequestProperty("Origin", "https://www.youtube.com")
            try {
                if (conn.responseCode !in 200..299) return@runCatching false
                conn.inputStream.use { input ->
                    part.outputStream().use { output ->
                        val buf = ByteArray(65536)
                        while (true) {
                            val read = input.read(buf)
                            if (read <= 0) break
                            output.write(buf, 0, read)
                        }
                    }
                }
                if (part.length() < 32 * 1024) {
                    part.delete()
                    return@runCatching false
                }
                if (destFile.exists()) destFile.delete()
                part.renameTo(destFile)
            } finally {
                conn.disconnect()
            }
        }.getOrElse {
            part.delete()
            false
        }
    }
}
