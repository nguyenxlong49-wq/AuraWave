package dev.aurawave.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

object LrcLibClient {
    suspend fun find(track: Track): List<LyricLine> = withContext(Dispatchers.IO) {
        runCatching {
            val title = URLEncoder.encode(track.title, "UTF-8")
            val artist = URLEncoder.encode(track.artist, "UTF-8")
            val connection = URL("https://lrclib.net/api/search?track_name=$title&artist_name=$artist")
                .openConnection() as HttpURLConnection
            connection.connectTimeout = 8000
            connection.readTimeout = 8000
            try {
                val json = connection.inputStream.bufferedReader().use { JSONArray(it.readText()) }
                val candidates = (0 until json.length()).mapNotNull { index ->
                    val item = json.optJSONObject(index) ?: return@mapNotNull null
                    LyricCandidate(item.optString("trackName"), item.optString("artistName"),
                        item.optDouble("duration", 0.0),
                        if (item.isNull("syncedLyrics")) "" else item.optString("syncedLyrics"))
                }
                LyricsMatcher.best(track, candidates)?.let { LrcParser.parse(it.syncedLyrics) }.orEmpty()
            } finally { connection.disconnect() }
        }.getOrDefault(emptyList())
    }
}
