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
 * - Vietnam Top 20 chart with high-res artwork & duration
 * - 1-character instant suggestions & original-only song search
 * - Direct full-track audio stream resolution via Innertube player clients
 * - Direct full-track download to phone storage (Music/AuraWave + offline_audio)
 */
object YouTubeMusicClient {
    private fun postJson(endpoint: String, payload: JSONObject, userAgent: String = "Mozilla/5.0"): JSONObject {
        val conn = URL(endpoint).openConnection() as HttpURLConnection
        conn.requestMethod = "POST"
        conn.doOutput = true
        conn.connectTimeout = 10000
        conn.readTimeout = 12000
        conn.setRequestProperty("Content-Type", "application/json")
        conn.setRequestProperty("User-Agent", userAgent)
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
        if (title.isBlank() || !TrackClassifier.isOriginalCandidate(title)) return null
        val metaRaw = colText(1)
        val parts = metaRaw.split("•").map { it.trim() }.filter { it.isNotBlank() }
        val artist = parts.firstOrNull { !it.equals("Bài hát", true) && !it.equals("Song", true) && !it.contains(":") }
            ?: "YouTube Music"
        val durationSec = parseDurationSec(metaRaw)
        val cover = extractThumbnail(item, vid)
        return Track(
            videoId = vid,
            title = title,
            artist = artist,
            album = parts.getOrNull(1)?.takeIf { !it.contains(":") }.orEmpty(),
            durationSec = durationSec,
            coverUrl = cover,
            isCachedOffline = false,
            mediaUri = ""
        )
    }

    suspend fun vietnamChart(): List<Track> = withContext(Dispatchers.IO) {
        runCatching {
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
    }

    suspend fun suggestions(query: String): List<String> = withContext(Dispatchers.IO) {
        if (query.isBlank()) return@withContext emptyList()
        runCatching {
            val payload = JSONObject().put("input", query).put("context", webRemixContext())
            val json = postJson("https://music.youtube.com/youtubei/v1/music/get_search_suggestions?prettyPrint=false", payload)
            val out = linkedSetOf<String>()
            visit(json) { obj ->
                val sug = obj.optJSONObject("searchSuggestionRenderer") ?: return@visit
                val text = runsText(sug.optJSONObject("suggestion")).trim()
                if (text.isNotBlank() && out.size < 6) out.add(text)
            }
            out.toList()
        }.getOrDefault(emptyList())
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
            results.values.toList()
        }.getOrDefault(emptyList())
    }

    /**
     * Resolves a direct full-track HTTPS audio stream URL using YouTube Innertube mobile clients
     * (ANDROID_VR -> IOS -> ANDROID fallback) so playback works anywhere on Android without a PC.
     */
    suspend fun resolveStreamUrl(videoId: String): String? = withContext(Dispatchers.IO) {
        if (videoId.length != 11) return@withContext null
        val clients = listOf(
            Triple("ANDROID_VR", "1.61.48", "com.google.android.apps.youtube.vr.oculus/1.61.48 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip"),
            Triple("IOS", "20.10.4", "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)"),
            Triple("ANDROID", "20.10.38", "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip")
        )
        for ((name, version, ua) in clients) {
            val url = runCatching {
                val clientObj = JSONObject()
                    .put("clientName", name)
                    .put("clientVersion", version)
                    .put("hl", "vi")
                    .put("gl", "VN")
                if (name == "ANDROID_VR") {
                    clientObj.put("androidSdkVersion", 32).put("deviceModel", "Quest 3")
                } else if (name == "IOS") {
                    clientObj.put("deviceMake", "Apple").put("deviceModel", "iPhone16,2")
                } else {
                    clientObj.put("androidSdkVersion", 34)
                }
                val payload = JSONObject()
                    .put("videoId", videoId)
                    .put("contentCheckOk", true)
                    .put("racyCheckOk", true)
                    .put("context", JSONObject().put("client", clientObj))
                val resp = postJson("https://www.youtube.com/youtubei/v1/player?prettyPrint=false", payload, ua)
                pickBestAudioUrl(resp)
            }.getOrNull()
            if (!url.isNullOrBlank()) return@withContext url
        }
        null
    }

    private fun pickBestAudioUrl(resp: JSONObject): String? {
        val sd = resp.optJSONObject("streamingData") ?: return null
        val adaptive = sd.optJSONArray("adaptiveFormats")
        var bestM4a: Pair<Int, String>? = null
        var bestAnyAudio: Pair<Int, String>? = null
        if (adaptive != null) {
            for (i in 0 until adaptive.length()) {
                val fmt = adaptive.optJSONObject(i) ?: continue
                val url = fmt.optString("url")
                if (url.isBlank()) continue
                val mime = fmt.optString("mimeType")
                val bitrate = fmt.optInt("bitrate", 0)
                if (mime.startsWith("audio/mp4")) {
                    if (bestM4a == null || bitrate > bestM4a.first) bestM4a = bitrate to url
                } else if (mime.startsWith("audio/")) {
                    if (bestAnyAudio == null || bitrate > bestAnyAudio.first) bestAnyAudio = bitrate to url
                }
            }
        }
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
            conn.setRequestProperty("User-Agent", "Mozilla/5.0")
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
