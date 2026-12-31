package dev.aurawave.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap

data class ResolvedAudioStream(
    val url: String,
    val userAgent: String,
    val clientTag: String,
    val resolvedAtMs: Long = System.currentTimeMillis()
)

private data class InnertubeClientSpec(
    val tag: String,
    val clientName: String,
    val clientVersion: String,
    val clientIdHeader: String,
    val userAgent: String,
    val needsVisitorData: Boolean,
    val extraFields: Map<String, Any>
)

/**
 * Hardened on-device YouTube Music client for Android:
 * - Dynamic WEB_REMIX version (live-extracted from music.youtube.com with date-derived fallback)
 * - Rotating 4-client Innertube stream resolver (VISIONOS -> IOS -> ANDROID -> ANDROID_TESTSUITE)
 *   with automatic 10-minute cooldown when a client hits HTTP 403/429 or LOGIN_REQUIRED
 * - Shared thread-safe stream cache + honest per-video error diagnostics for PlaybackService
 */
object YouTubeMusicClient {
    const val STREAM_USER_AGENT =
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15"

    private const val STREAM_CACHE_TTL_MS = 35 * 60 * 1000L
    private const val CLIENT_COOLDOWN_MS = 10 * 60 * 1000L

    @Volatile
    private var cachedVisitorData: String = ""

    @Volatile
    private var cachedVisitorAt: Long = 0L

    @Volatile
    private var cachedWebRemixVersion: String = ""

    @Volatile
    private var cachedWebRemixAt: Long = 0L

    private val streamCache = ConcurrentHashMap<String, ResolvedAudioStream>()
    private val clientCooldownUntil = ConcurrentHashMap<String, Long>()
    private val lastResolveErrors = ConcurrentHashMap<String, String>()

    private val clientPool = listOf(
        InnertubeClientSpec(
            tag = "VISIONOS_0.1",
            clientName = "VISIONOS",
            clientVersion = "0.1",
            clientIdHeader = "101",
            userAgent = STREAM_USER_AGENT,
            needsVisitorData = true,
            extraFields = mapOf(
                "osName" to "visionOS",
                "osVersion" to "1.0",
                "deviceMake" to "Apple",
                "deviceModel" to "RealityDevice14,1"
            )
        ),
        InnertubeClientSpec(
            tag = "IOS_20.10.4",
            clientName = "IOS",
            clientVersion = "20.10.4",
            clientIdHeader = "5",
            userAgent = "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
            needsVisitorData = true,
            extraFields = mapOf(
                "deviceMake" to "Apple",
                "deviceModel" to "iPhone16,2",
                "osName" to "iPhone",
                "osVersion" to "18.3.2.22D82"
            )
        ),
        InnertubeClientSpec(
            tag = "ANDROID_20.10.38",
            clientName = "ANDROID",
            clientVersion = "20.10.38",
            clientIdHeader = "3",
            userAgent = "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip",
            needsVisitorData = false,
            extraFields = mapOf(
                "androidSdkVersion" to 34,
                "osName" to "Android",
                "osVersion" to "14"
            )
        ),
        InnertubeClientSpec(
            tag = "ANDROID_TESTSUITE_1.9",
            clientName = "ANDROID_TESTSUITE",
            clientVersion = "1.9",
            clientIdHeader = "30",
            userAgent = "com.google.android.youtube/1.9 (Linux; U; Android 14) gzip",
            needsVisitorData = false,
            extraFields = mapOf(
                "androidSdkVersion" to 34,
                "osName" to "Android",
                "osVersion" to "14"
            )
        )
    )

    fun lastErrorFor(videoId: String): String? = lastResolveErrors[videoId]

    /**
     * Pure, deterministic extractor for `aurawave://track/<11-char-videoId>` or `aurawave://<11-char-videoId>`.
     * Never confuses the URI host `"track"` with the actual 11-character YouTube videoId!
     */
    fun extractAuraWaveVideoId(rawUri: String): String? {
        val trimmed = rawUri.trim()
        if (!trimmed.startsWith("aurawave://", ignoreCase = true)) return null
        val withoutScheme = trimmed.substringAfter("://").substringBefore("?").substringBefore("#")
        val segments = withoutScheme.split('/').filter { it.isNotBlank() }
        // Check from rightmost path segment backwards for a valid 11-char YouTube videoId
        for (i in segments.indices.reversed()) {
            val cand = segments[i].trim()
            if (cand.length == 11 && cand.all { it.isLetterOrDigit() || it == '_' || it == '-' }) {
                return cand
            }
        }
        return null
    }

    /**
     * Evicts cached URL on playback error.
     * Note: VISIONOS_0.1 is YouTube's primary unthrottled full-track client; instead of locking
     * VISIONOS_0.1 out for 10 minutes on a single network/token hiccup, we force-refresh `visitorData`
     * so retry #1 immediately gets a fresh VISIONOS session!
     */
    fun invalidateCachedStream(videoId: String, penalizeClient: Boolean = true) {
        val prev = streamCache.remove(videoId)
        if (prev?.clientTag == "VISIONOS_0.1") {
            cachedVisitorData = ""
            cachedVisitorAt = 0L
        } else if (penalizeClient && prev != null) {
            clientCooldownUntil[prev.clientTag] = System.currentTimeMillis() + CLIENT_COOLDOWN_MS
        }
    }

    private fun resolveWebRemixVersion(): String {
        val now = System.currentTimeMillis()
        if (cachedWebRemixVersion.isNotBlank() && now - cachedWebRemixAt < 12 * 60 * 60 * 1000L) {
            return cachedWebRemixVersion
        }
        val live = runCatching {
            val conn = URL("https://music.youtube.com/sw.js_data").openConnection() as HttpURLConnection
            conn.connectTimeout = 4000
            conn.readTimeout = 4000
            conn.setRequestProperty("User-Agent", STREAM_USER_AGENT)
            try {
                if (conn.responseCode in 200..299) {
                    val text = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
                    Regex("""1\.\d{8}\.\d{2}\.\d{2}""").find(text)?.value.orEmpty()
                } else ""
            } finally {
                conn.disconnect()
            }
        }.getOrDefault("")

        val chosen = live.ifBlank {
            val datePart = SimpleDateFormat("yyyyMMdd", Locale.US).format(Date(now - 2 * 86_400_000L))
            "1.$datePart.01.00"
        }
        cachedWebRemixVersion = chosen
        cachedWebRemixAt = now
        return chosen
    }

    private fun postJson(
        endpoint: String,
        payload: JSONObject,
        userAgent: String = STREAM_USER_AGENT,
        extraHeaders: Map<String, String> = emptyMap()
    ): Pair<Int, JSONObject> {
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
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            code to (if (body.isBlank()) JSONObject() else runCatching { JSONObject(body) }.getOrDefault(JSONObject()))
        } finally {
            conn.disconnect()
        }
    }

    private fun webRemixContext(): JSONObject = JSONObject().put(
        "client",
        JSONObject()
            .put("clientName", "WEB_REMIX")
            .put("clientVersion", resolveWebRemixVersion())
            .put("hl", "vi")
            .put("gl", "VN")
    )

    private fun fetchFreshVisitorData(forceRefresh: Boolean = false): String {
        val now = System.currentTimeMillis()
        if (!forceRefresh && cachedVisitorData.isNotBlank() && now - cachedVisitorAt < 25 * 60 * 1000L) {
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
            val (_, resp) = postJson(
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
            val (_, chart) = postJson("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false", chartPayload)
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
            val (_, listJson) = postJson("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false", listPayload)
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

    suspend fun suggestBundle(query: String): Pair<List<String>, List<Track>> = withContext(Dispatchers.IO) {
        if (query.isBlank()) return@withContext emptyList<String>() to emptyList()
        runCatching {
            val payload = JSONObject().put("input", query).put("context", webRemixContext())
            val (_, json) = postJson("https://music.youtube.com/youtubei/v1/music/get_search_suggestions?prettyPrint=false", payload)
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

    fun searchSongsBlocking(query: String, limit: Int = 18): List<Track> {
        if (query.isBlank()) return emptyList()
        return runCatching {
            val payload = JSONObject()
                .put("query", query)
                .put("params", "EgWKAQIIAWoMEAMQBBAJEAoQBRAV")
                .put("context", webRemixContext())
            val (_, json) = postJson("https://music.youtube.com/youtubei/v1/search?prettyPrint=false", payload)
            val results = linkedMapOf<String, Track>()
            visit(json) { obj ->
                if (results.size >= limit) return@visit
                val track = parseResponsiveTrack(obj) ?: return@visit
                if (!results.containsKey(track.videoId)) results[track.videoId] = track
            }
            results.values.sortedByDescending { it.isVerified }
        }.getOrDefault(emptyList())
    }

    suspend fun searchSongs(query: String, limit: Int = 18): List<Track> = withContext(Dispatchers.IO) {
        searchSongsBlocking(query, limit)
    }

    suspend fun fetchRadioMix(seedVideoId: String, limit: Int = 12): List<Track> = withContext(Dispatchers.IO) {
        if (seedVideoId.length != 11) return@withContext emptyList()
        runCatching {
            val payload = JSONObject()
                .put("videoId", seedVideoId)
                .put("playlistId", "RDAMVM$seedVideoId")
                .put("isAudioOnly", true)
                .put("context", webRemixContext())
            val (_, json) = postJson(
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
            results.values.toList()
        }.getOrDefault(emptyList())
    }

    private fun tryResolveWithClient(
        videoId: String,
        spec: InnertubeClientSpec,
        visitorData: String
    ): Result<ResolvedAudioStream> = runCatching {
        val clientObj = JSONObject()
            .put("clientName", spec.clientName)
            .put("clientVersion", spec.clientVersion)
            .put("hl", "en")
            .put("gl", "VN")
        spec.extraFields.forEach { (k, v) -> clientObj.put(k, v) }
        if (spec.needsVisitorData && visitorData.isNotBlank()) {
            clientObj.put("visitorData", visitorData)
        }
        val payload = JSONObject()
            .put("videoId", videoId)
            .put("contentCheckOk", true)
            .put("racyCheckOk", true)
            .put("context", JSONObject().put("client", clientObj))

        val headers = mutableMapOf(
            "X-YouTube-Client-Name" to spec.clientIdHeader,
            "X-YouTube-Client-Version" to spec.clientVersion,
            "Origin" to "https://www.youtube.com"
        )
        if (spec.needsVisitorData && visitorData.isNotBlank()) {
            headers["X-Goog-Visitor-Id"] = visitorData
        }

        val (httpCode, resp) = postJson(
            "https://www.youtube.com/youtubei/v1/player?prettyPrint=false",
            payload,
            spec.userAgent,
            headers
        )
        if (httpCode !in 200..299) {
            if ((httpCode == 403 || httpCode == 429) && spec.tag != "VISIONOS_0.1") {
                clientCooldownUntil[spec.tag] = System.currentTimeMillis() + CLIENT_COOLDOWN_MS
            }
            throw IllegalStateException("${spec.tag}: HTTP $httpCode")
        }
        val status = resp.optJSONObject("playabilityStatus")?.optString("status").orEmpty()
        if (status != "OK") {
            val reason = resp.optJSONObject("playabilityStatus")?.optString("reason").orEmpty().ifBlank { status }
            if (status == "LOGIN_REQUIRED" && spec.tag != "VISIONOS_0.1") {
                clientCooldownUntil[spec.tag] = System.currentTimeMillis() + CLIENT_COOLDOWN_MS
            }
            throw IllegalStateException("${spec.tag}: $status ($reason)")
        }
        val url = pickBestAudioUrl(resp)
            ?: throw IllegalStateException("${spec.tag}: không có URL âm thanh trực tiếp")
        ResolvedAudioStream(url = url, userAgent = spec.userAgent, clientTag = spec.tag)
    }

    /**
     * Thread-safe blocking stream resolver used by BOTH `PlaybackService` (`ResolvingDataSource`)
     * on ExoPlayer's loader thread AND coroutines on `Dispatchers.IO`.
     */
    fun resolveStreamBlocking(videoId: String, forceRefresh: Boolean = false): ResolvedAudioStream? {
        if (videoId.length != 11) return null
        val targetVid = if (videoId.startsWith("sp_")) {
            SpotifyChartClient.resolveVirtualIdBlocking(videoId) ?: return null
        } else {
            videoId
        }
        if (targetVid != videoId) {
            return resolveStreamBlocking(targetVid, forceRefresh)
        }
        val now = System.currentTimeMillis()
        if (!forceRefresh) {
            val cached = streamCache[videoId]
            if (cached != null && now - cached.resolvedAtMs < STREAM_CACHE_TTL_MS) {
                return cached
            }
        }

        // Evict stale cache entries periodically
        if (streamCache.size > 96) {
            streamCache.entries.removeIf { now - it.value.resolvedAtMs >= STREAM_CACHE_TTL_MS }
        }

        var visitorData = fetchFreshVisitorData(forceRefresh = forceRefresh)
        val errors = mutableListOf<String>()

        // Always try VISIONOS_0.1 first (full-track unthrottled); if cached visitorData expired,
        // self-heal once with a freshly minted visitorData before falling back to IOS/ANDROID!
        val visionSpec = clientPool.first()
        val firstVisionTry = tryResolveWithClient(videoId, visionSpec, visitorData)
        firstVisionTry.onSuccess { resolved ->
            lastResolveErrors.remove(videoId)
            streamCache[videoId] = resolved
            return resolved
        }.onFailure { err ->
            errors += (err.message ?: visionSpec.tag)
        }

        if (!forceRefresh) {
            visitorData = fetchFreshVisitorData(forceRefresh = true)
            if (visitorData.isNotBlank()) {
                tryResolveWithClient(videoId, visionSpec, visitorData).onSuccess { resolved ->
                    lastResolveErrors.remove(videoId)
                    streamCache[videoId] = resolved
                    return resolved
                }
            }
        }

        // Fallback clients (IOS -> ANDROID)
        val fallbackClients = clientPool.drop(1)
        val activeFallbacks = fallbackClients.filter { (clientCooldownUntil[it.tag] ?: 0L) <= now }
        val orderedFallbacks = if (activeFallbacks.isNotEmpty()) {
            activeFallbacks + fallbackClients.filterNot { it in activeFallbacks }
        } else {
            fallbackClients
        }

        for (spec in orderedFallbacks) {
            tryResolveWithClient(videoId, spec, visitorData)
                .onSuccess { resolved ->
                    lastResolveErrors.remove(videoId)
                    streamCache[videoId] = resolved
                    return resolved
                }
                .onFailure { err ->
                    errors += (err.message ?: spec.tag)
                }
        }

        if (errors.isNotEmpty()) {
            lastResolveErrors[videoId] = errors.joinToString(" | ")
        }
        return null
    }

    suspend fun resolveStream(videoId: String, forceRefresh: Boolean = false): ResolvedAudioStream? =
        withContext(Dispatchers.IO) { resolveStreamBlocking(videoId, forceRefresh) }

    suspend fun resolveStreamUrl(videoId: String): String? =
        resolveStream(videoId, forceRefresh = false)?.url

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
        val resolved = resolveStream(videoId) ?: return@withContext false
        destFile.parentFile?.mkdirs()
        val part = File(destFile.parentFile, "${destFile.name}.part")
        runCatching {
            val conn = URL(resolved.url).openConnection() as HttpURLConnection
            conn.connectTimeout = 12000
            conn.readTimeout = 30000
            conn.setRequestProperty("User-Agent", resolved.userAgent)
            conn.setRequestProperty("Origin", "https://www.youtube.com")
            try {
                if (conn.responseCode !in 200..299) {
                    if (conn.responseCode == 403 || conn.responseCode == 429) {
                        invalidateCachedStream(videoId, penalizeClient = true)
                    }
                    return@runCatching false
                }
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
