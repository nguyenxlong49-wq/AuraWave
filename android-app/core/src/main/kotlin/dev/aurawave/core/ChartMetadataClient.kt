package dev.aurawave.core

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/** Retrieves chart metadata only. No audio URLs are resolved here. */
object ChartMetadataClient {
    private fun browse(payload: JSONObject): JSONObject {
        val connection = URL("https://music.youtube.com/youtubei/v1/browse?prettyPrint=false")
            .openConnection() as HttpURLConnection
        connection.requestMethod = "POST"
        connection.doOutput = true
        connection.connectTimeout = 8000
        connection.readTimeout = 8000
        connection.setRequestProperty("Content-Type", "application/json")
        return try {
            connection.outputStream.use { it.write(payload.toString().toByteArray(Charsets.UTF_8)) }
            connection.inputStream.bufferedReader().use { JSONObject(it.readText()) }
        } finally { connection.disconnect() }
    }
    private fun request(id: String) = JSONObject().put("browseId", id).put("context",
        JSONObject().put("client", JSONObject().put("clientName", "WEB_REMIX")
            .put("clientVersion", "1.20250212.01.00").put("hl", "vi").put("gl", "VN")))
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
    private fun runs(value: JSONObject?): String {
        val array = value?.optJSONArray("runs") ?: return ""
        return (0 until array.length()).joinToString("") { array.optJSONObject(it)?.optString("text").orEmpty() }
    }
    suspend fun vietnam(): List<Track> = withContext(Dispatchers.IO) {
        runCatching {
            val chart = browse(request("FEmusic_charts")
                .put("formData", JSONObject().put("selectedValues", JSONArray().put("VN"))))
            var playlist: String? = null
            visit(chart) { obj ->
                val item = obj.optJSONObject("musicTwoRowItemRenderer")
                val id = item?.optJSONObject("navigationEndpoint")?.optJSONObject("browseEndpoint")?.optString("browseId")
                if (playlist == null && id?.startsWith("VL") == true) playlist = id
            }
            val id = playlist ?: return@runCatching emptyList()
            val results = linkedMapOf<String, Track>()
            visit(browse(request(id))) { obj ->
                val item = obj.optJSONObject("musicResponsiveListItemRenderer") ?: return@visit
                val vid = item.optJSONObject("playlistItemData")?.optString("videoId") ?: return@visit
                if (results.size >= 20 || vid.isBlank() || results.containsKey(vid)) return@visit
                val columns = item.optJSONArray("flexColumns") ?: return@visit
                fun column(index: Int) = columns.optJSONObject(index)
                    ?.optJSONObject("musicResponsiveListItemFlexColumnRenderer")?.optJSONObject("text")
                val title = runs(column(0))
                if (title.isBlank() || !TrackClassifier.isOriginalCandidate(title)) return@visit
                val artist = runs(column(1)).substringBefore(" • ").ifBlank { "YouTube Music" }
                results[vid] = Track(vid, title, artist, "", 0, "", false, "")
            }
            results.values.toList()
        }.getOrDefault(emptyList())
    }
}
