package dev.aurawave.app

import android.content.ComponentName
import android.content.ContentValues
import android.content.Context
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.widget.Toast
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import dev.aurawave.core.*
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.*
import java.io.File
import java.util.UUID

/**
 * Full on-device Android audio controller:
 * - Instant 0ms playback for downloaded offline tracks
 * - Live YouTube Music full-track streaming via Innertube when online
 * - 1-character live YouTube Music suggestions + original-only song search
 * - Hard-drive offline download to Music/AuraWave (MediaStore) + private offline_audio
 * - 1-click delete from both phone storage (Music/AuraWave) & internal cache
 * - AES-256-GCM + AndroidKeyStore encrypted user vault
 */
class DeviceController(private val context: Context) : AuraWaveController {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mutablePlayback = MutableStateFlow(PlaybackState())
    private val mutableLibrary = MutableStateFlow(VaultSummary())
    private val mutableLyrics = MutableStateFlow<List<LyricLine>>(emptyList())
    val lyrics = mutableLyrics.asStateFlow()
    private val mutableLyricsLoading = MutableStateFlow(false)
    val lyricsLoading = mutableLyricsLoading.asStateFlow()
    private val mutableChart = MutableStateFlow<List<Track>>(emptyList())
    val chart = mutableChart.asStateFlow()
    private val mutableSmartPlaylists = MutableStateFlow<List<SmartPlaylist>>(emptyList())
    val smartPlaylists = mutableSmartPlaylists.asStateFlow()
    private val mutableSmartRefreshing = MutableStateFlow(false)
    val smartRefreshing = mutableSmartRefreshing.asStateFlow()
    private val mutableDownloading = MutableStateFlow<Set<String>>(emptySet())
    val downloading = mutableDownloading.asStateFlow()

    private val lyricsByTrack = mutableMapOf<String, List<LyricLine>>()
    private val lyricRequests = mutableSetOf<String>()
    override val playback = mutablePlayback.asStateFlow()
    override val library = mutableLibrary.asStateFlow()

    private val tracks = linkedMapOf<String, Track>()
    private val resolvedStreamCache = mutableMapOf<String, Pair<Long, String>>()
    private var currentQueue: List<Track> = emptyList()
    private var currentQueueIndex: Int = -1
    private var player: MediaController? = null

    private val future = MediaController.Builder(
        context,
        SessionToken(context, ComponentName(context, PlaybackService::class.java))
    ).buildAsync()
    private val handler = Handler(Looper.getMainLooper())
    private val directory = File(context.filesDir, "offline_audio")
    private val vault = EncryptedVault(File(context.filesDir, "vault/aurawave_vault.enc"))

    private val tick = object : Runnable {
        override fun run() {
            if (player?.isPlaying == true) updatePlayback()
            handler.postDelayed(this, 100)
        }
    }

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            updatePlayback()
        }
        override fun onPlaybackStateChanged(playbackState: Int) {
            if (playbackState == Player.STATE_ENDED && currentQueue.size > 1) {
                skipNext()
            }
            updatePlayback()
        }
        override fun onPlayerError(error: PlaybackException) {
            val cur = mutablePlayback.value.track
            if (cur != null) {
                resolvedStreamCache.remove(cur.videoId)
            }
            Toast.makeText(
                context,
                "Lỗi phát nhạc (${error.errorCodeName}) — đang thử lại...",
                Toast.LENGTH_SHORT
            ).show()
            updatePlayback()
        }
    }

    init {
        future.addListener({
            runCatching { future.get() }.getOrNull()?.let {
                player = it
                it.addListener(listener)
                updatePlayback()
            }
        }, context.mainExecutor)
        handler.post(tick)

        scope.launch {
            val restored = withContext(Dispatchers.IO) {
                runCatching { vault.load() }.getOrDefault(VaultSummary())
            }
            (restored.favorites + restored.recent).forEach { tracks[it.videoId] = it }
            val savedOffline = withContext(Dispatchers.IO) { scanOfflineFiles() }
            savedOffline.forEach { t ->
                val existing = tracks[t.videoId]
                tracks[t.videoId] = if (existing != null) {
                    existing.copy(isCachedOffline = true, mediaUri = t.mediaUri)
                } else t
            }
            val offlineIds = savedOffline.map { it.videoId }.toSet()
            mutableLibrary.value = VaultSummary(
                favorites = restored.favorites.map { it.copy(isCachedOffline = it.videoId in offlineIds) },
                offline = savedOffline.map { tracks[it.videoId] ?: it },
                recent = restored.recent.map { it.copy(isCachedOffline = it.videoId in offlineIds) }
            )
            // Fetch live Vietnam Top 20 chart with real covers & durations
            val chartTracks = YouTubeMusicClient.vietnamChart().map { ct ->
                val localFile = findOfflineFile(ct.videoId)
                val merged = if (localFile != null) {
                    ct.copy(isCachedOffline = true, mediaUri = Uri.fromFile(localFile).toString())
                } else ct
                tracks[merged.videoId] = merged
                merged
            }
            mutableChart.value = chartTracks
            refreshSmartPlaylists()
        }
    }

    fun refreshSmartPlaylists() {
        if (mutableSmartRefreshing.value) return
        scope.launch {
            mutableSmartRefreshing.value = true
            try {
                val generated = withContext(Dispatchers.IO) {
                    SmartPlaylistEngine.generate(mutableLibrary.value, mutableChart.value)
                }
                val enriched = generated.map { sp ->
                    val mergedTracks = sp.tracks.map { t ->
                        val localFile = findOfflineFile(t.videoId)
                        val merged = if (localFile != null) {
                            t.copy(isCachedOffline = true, mediaUri = Uri.fromFile(localFile).toString())
                        } else t
                        tracks[merged.videoId] = merged
                        merged
                    }
                    sp.copy(tracks = mergedTracks)
                }
                mutableSmartPlaylists.value = enriched
            } finally {
                mutableSmartRefreshing.value = false
            }
        }
    }

    private fun findOfflineFile(videoId: String): File? {
        for (ext in listOf("m4a", "webm", "audio")) {
            val f = File(directory, "$videoId.$ext")
            if (f.isFile && f.length() > 32 * 1024) return f
        }
        return null
    }

    private fun scanOfflineFiles(): List<Track> {
        return directory.listFiles()
            ?.filter { it.isFile && !it.name.endsWith(".part") && it.length() > 32 * 1024 }
            ?.mapNotNull { file ->
                val id = file.nameWithoutExtension
                val fromVault = tracks[id]
                if (fromVault != null) {
                    fromVault.copy(isCachedOffline = true, mediaUri = Uri.fromFile(file).toString())
                } else {
                    readTrack(Uri.fromFile(file), id, true)
                }
            }.orEmpty()
    }

    private fun readTrack(uri: Uri, id: String, cached: Boolean): Track? {
        val reader = MediaMetadataRetriever()
        return try {
            if (uri.scheme == "file") reader.setDataSource(uri.path)
            else reader.setDataSource(context, uri)
            fun field(key: Int) = reader.extractMetadata(key).orEmpty()
            Track(
                id,
                field(MediaMetadataRetriever.METADATA_KEY_TITLE).ifBlank { uri.lastPathSegment.orEmpty() },
                field(MediaMetadataRetriever.METADATA_KEY_ARTIST).ifBlank { "Unknown Artist" },
                field(MediaMetadataRetriever.METADATA_KEY_ALBUM),
                (field(MediaMetadataRetriever.METADATA_KEY_DURATION).toLongOrNull() ?: 0L).div(1000).toInt(),
                "",
                cached,
                uri.toString()
            )
        } catch (_: Exception) {
            null
        } finally {
            runCatching { reader.release() }
        }
    }

    fun importAudio(uri: Uri) {
        scope.launch {
            val imported = withContext(Dispatchers.IO) {
                val id = UUID.randomUUID().toString()
                val source = readTrack(uri, id, false) ?: return@withContext null
                directory.mkdirs()
                val file = File(directory, "$id.m4a")
                val part = File(directory, "$id.part")
                try {
                    context.contentResolver.openInputStream(uri)?.use { input ->
                        part.outputStream().use { input.copyTo(it) }
                    } ?: return@withContext null
                    if (!part.renameTo(file)) {
                        part.delete()
                        return@withContext null
                    }
                    source.copy(isCachedOffline = true, mediaUri = Uri.fromFile(file).toString())
                } catch (_: Exception) {
                    part.delete()
                    null
                }
            }
            if (imported != null) {
                tracks[imported.videoId] = imported
                publishLibrary()
                Toast.makeText(context, "Đã thêm \"${imported.title}\" vào Offline", Toast.LENGTH_SHORT).show()
            }
        }
    }

    private fun publishLibrary() {
        val offlineList = tracks.values.filter { it.isCachedOffline && findOfflineFile(it.videoId) != null }
        val offlineIds = offlineList.map { it.videoId }.toSet()
        val old = mutableLibrary.value
        val updated = VaultSummary(
            favorites = old.favorites.map { it.copy(isCachedOffline = it.videoId in offlineIds) },
            offline = offlineList,
            recent = old.recent.map { it.copy(isCachedOffline = it.videoId in offlineIds) }
        )
        mutableLibrary.value = updated
        mutableChart.value = mutableChart.value.map { it.copy(isCachedOffline = it.videoId in offlineIds) }
        mutableSmartPlaylists.value = mutableSmartPlaylists.value.map { sp ->
            sp.copy(tracks = sp.tracks.map { it.copy(isCachedOffline = it.videoId in offlineIds) })
        }
        persistVault(updated)
    }

    private fun ensureLyricsLoaded(track: Track, isCurrent: Boolean = true) {
        val cached = lyricsByTrack[track.videoId] ?: LrcLibClient.getCached(track.videoId)
        if (cached != null) {
            lyricsByTrack[track.videoId] = cached
            if (isCurrent) {
                mutableLyrics.value = cached
                mutableLyricsLoading.value = false
            }
            return
        }
        if (isCurrent) {
            mutableLyrics.value = emptyList()
            mutableLyricsLoading.value = true
        }
        if (!lyricRequests.add(track.videoId)) return
        scope.launch {
            val lines = LrcLibClient.find(track)
            lyricsByTrack[track.videoId] = lines
            lyricRequests.remove(track.videoId)
            if (mutablePlayback.value.track?.videoId == track.videoId) {
                mutableLyrics.value = lines
                mutableLyricsLoading.value = false
            }
        }
    }

    private fun updatePlayback() {
        val p = player ?: return
        val mediaId = p.currentMediaItem?.mediaId
        val track = (if (mediaId != null) tracks[mediaId] else null) ?: mutablePlayback.value.track
        if (track != null && track.videoId !in lyricsByTrack) {
            ensureLyricsLoaded(track, isCurrent = true)
        } else if (track != null) {
            mutableLyrics.value = lyricsByTrack[track.videoId].orEmpty()
            mutableLyricsLoading.value = false
        }
        val dur = p.duration.coerceAtLeast(0) / 1000.0
        mutablePlayback.value = PlaybackState(
            track = track,
            playing = p.isPlaying,
            positionSec = p.currentPosition.coerceAtLeast(0) / 1000.0,
            durationSec = if (dur > 0.0) dur else (track?.durationSec?.toDouble() ?: 0.0)
        )
    }

    fun importLyrics(uri: Uri) {
        val id = mutablePlayback.value.track?.videoId ?: return
        scope.launch {
            val lines = withContext(Dispatchers.IO) {
                runCatching {
                    context.contentResolver.openInputStream(uri)?.bufferedReader(Charsets.UTF_8)
                        ?.use { LrcParser.parse(it.readText()) }.orEmpty()
                }.getOrDefault(emptyList())
            }
            lyricsByTrack[id] = lines
            updatePlayback()
        }
    }

    override fun playTrack(track: Track, queue: List<Track>) {
        tracks[track.videoId] = track
        val list = queue.ifEmpty { listOf(track) }.distinctBy { it.videoId }
        list.forEach { if (!tracks.containsKey(it.videoId)) tracks[it.videoId] = it }
        currentQueue = list
        currentQueueIndex = list.indexOfFirst { it.videoId == track.videoId }.coerceAtLeast(0)

        // Immediately reflect selected track & start loading lyrics in parallel with audio stream!
        mutablePlayback.value = PlaybackState(track, false, 0.0, track.durationSec.toDouble())
        ensureLyricsLoaded(track, isCurrent = true)
        // Pre-fetch next track lyrics in background for instant 0ms lyrics on track change
        list.getOrNull(currentQueueIndex + 1)?.let { nextTrack ->
            ensureLyricsLoaded(nextTrack, isCurrent = false)
        }
        val old = mutableLibrary.value
        val updatedRecent = (listOf(track) + old.recent.filterNot { it.videoId == track.videoId }).take(50)
        mutableLibrary.value = old.copy(recent = updatedRecent)
        persistVault(mutableLibrary.value)

        scope.launch {
            val localFile = findOfflineFile(track.videoId)
            val playableUri = when {
                localFile != null -> Uri.fromFile(localFile).toString()
                track.mediaUri.startsWith("file://") || track.mediaUri.startsWith("content://") -> track.mediaUri
                else -> {
                    val cached = resolvedStreamCache[track.videoId]
                    val now = System.currentTimeMillis()
                    if (cached != null && now - cached.first < 45 * 60 * 1000L) {
                        cached.second
                    } else {
                        val fresh = YouTubeMusicClient.resolveStreamUrl(track.videoId)
                        if (!fresh.isNullOrBlank()) {
                            resolvedStreamCache[track.videoId] = now to fresh
                        }
                        fresh
                    }
                }
            }

            if (playableUri.isNullOrBlank()) {
                Toast.makeText(context, "Không thể lấy luồng phát cho \"${track.title}\"", Toast.LENGTH_SHORT).show()
                return@launch
            }

            // Wait up to 3 seconds for MediaController to finish binding on cold launch
            var p = player
            if (p == null) {
                repeat(30) {
                    delay(100)
                    p = player
                    if (p != null) return@repeat
                }
            }
            val activePlayer = p ?: run {
                Toast.makeText(context, "Đang khởi động trình phát nhạc, vui lòng chạm lại", Toast.LENGTH_SHORT).show()
                return@launch
            }

            val meta = MediaMetadata.Builder()
                .setTitle(track.title)
                .setArtist(track.artist)
                .apply {
                    if (track.coverUrl.isNotBlank()) setArtworkUri(Uri.parse(track.coverUrl))
                }
                .build()
            val item = MediaItem.Builder()
                .setMediaId(track.videoId)
                .setUri(playableUri)
                .setMediaMetadata(meta)
                .build()
            activePlayer.setMediaItem(item)
            activePlayer.prepare()
            activePlayer.play()
            updatePlayback()
        }
    }

    override fun togglePlay() {
        player?.let { if (it.isPlaying) it.pause() else it.play() }
    }

    override fun seekTo(sec: Double) {
        player?.seekTo((sec.coerceAtLeast(0.0) * 1000).toLong())
        updatePlayback()
    }

    override fun skipNext() {
        if (currentQueue.isEmpty()) return
        val nextIdx = (currentQueueIndex + 1) % currentQueue.size
        playTrack(currentQueue[nextIdx], currentQueue)
    }

    override fun skipPrev() {
        val p = player
        if (p != null && p.currentPosition > 3000) {
            p.seekTo(0)
            return
        }
        if (currentQueue.isEmpty()) return
        val prevIdx = if (currentQueueIndex > 0) currentQueueIndex - 1 else currentQueue.lastIndex
        playTrack(currentQueue[prevIdx], currentQueue)
    }

    override fun instantSearch(query: String): Flow<SearchSuggestionState> = flow {
        val trimmed = query.trim()
        val local = LocalSearch.search(trimmed, tracks.values.toList())
        emit(local)
        if (trimmed.isEmpty()) return@flow

        delay(130)
        // Stage 1 (~120ms): Instant autocomplete keywords + instant song suggestions
        val (remoteKeywords, instantSongs) = YouTubeMusicClient.suggestBundle(trimmed)
        val cleanInstant = (local.tracks + instantSongs)
            .filter { TrackClassifier.isOriginalCandidate(it.title, it.artist, it.album, it.durationSec) }
            .distinctBy { it.videoId }
            .map { t ->
                val enriched = t.copy(isCachedOffline = findOfflineFile(t.videoId) != null)
                tracks[enriched.videoId] = enriched
                enriched
            }
        val mergedKeywords = (remoteKeywords + local.keywords)
            .filter { TrackClassifier.isOriginalCandidate(it) }
            .distinct()
            .take(6)
        emit(SearchSuggestionState(trimmed, cleanInstant, mergedKeywords))

        // Stage 2: Full original-only song results (for 1-2 char queries, use top autocomplete keyword!)
        val searchTarget = if (trimmed.length <= 2 && mergedKeywords.isNotEmpty()) {
            mergedKeywords.first()
        } else {
            trimmed
        }
        val remoteSongs = YouTubeMusicClient.searchSongs(searchTarget, 16)
        val mergedTracks = (cleanInstant + remoteSongs)
            .filter { TrackClassifier.isOriginalCandidate(it.title, it.artist, it.album, it.durationSec) }
            .distinctBy { it.videoId }
            .map { t ->
                val enriched = t.copy(isCachedOffline = findOfflineFile(t.videoId) != null)
                tracks[enriched.videoId] = enriched
                enriched
            }
        emit(SearchSuggestionState(trimmed, mergedTracks, mergedKeywords))
    }

    override fun toggleFavorite(track: Track) {
        tracks[track.videoId] = track
        val old = mutableLibrary.value
        val favorites = if (old.favorites.any { it.videoId == track.videoId }) {
            old.favorites.filterNot { it.videoId == track.videoId }
        } else {
            listOf(track) + old.favorites
        }
        val updated = old.copy(favorites = favorites)
        mutableLibrary.value = updated
        persistVault(updated)
    }

    override fun downloadOffline(track: Track) {
        if (findOfflineFile(track.videoId) != null || track.videoId in mutableDownloading.value) return
        mutableDownloading.value = mutableDownloading.value + track.videoId
        Toast.makeText(context, "Đang tải \"${track.title}\" về bộ nhớ máy...", Toast.LENGTH_SHORT).show()

        scope.launch {
            val destFile = File(directory, "${track.videoId}.m4a")
            val ok = withContext(Dispatchers.IO) {
                val downloaded = YouTubeMusicClient.downloadAudioToFile(track.videoId, destFile)
                if (downloaded) {
                    exportToPhoneMusicStorage(track, destFile)
                }
                downloaded
            }
            mutableDownloading.value = mutableDownloading.value - track.videoId
            if (ok) {
                val cachedTrack = track.copy(
                    isCachedOffline = true,
                    mediaUri = Uri.fromFile(destFile).toString()
                )
                tracks[cachedTrack.videoId] = cachedTrack
                publishLibrary()
                Toast.makeText(context, "Đã lưu vào Music/AuraWave (Offline 0ms)", Toast.LENGTH_SHORT).show()
            } else {
                Toast.makeText(context, "Không tải được \"${track.title}\". Vui lòng thử lại.", Toast.LENGTH_SHORT).show()
            }
        }
    }

    override fun deleteOffline(track: Track) {
        scope.launch {
            withContext(Dispatchers.IO) {
                for (ext in listOf("m4a", "webm", "audio", "part")) {
                    val f = File(directory, "${track.videoId}.$ext")
                    if (f.exists()) f.delete()
                }
                deleteFromPhoneMusicStorage(track.videoId)
            }
            val current = tracks[track.videoId] ?: track
            tracks[track.videoId] = current.copy(isCachedOffline = false, mediaUri = "")
            publishLibrary()
            Toast.makeText(context, "Đã xóa \"${track.title}\" khỏi bộ nhớ điện thoại", Toast.LENGTH_SHORT).show()
        }
    }

    private fun safeName(raw: String, maxLen: Int): String =
        raw.replace(Regex("[<>:\"/\\\\|?*\\p{Cntrl}]"), " ")
            .replace(Regex("\\s+"), " ")
            .trim()
            .take(maxLen)

    private fun exportToPhoneMusicStorage(track: Track, sourceFile: File) {
        runCatching {
            deleteFromPhoneMusicStorage(track.videoId)
            val titlePart = safeName(track.title, 60).ifBlank { track.videoId }
            val artistPart = safeName(track.artist, 40)
            val displayName = if (artistPart.isBlank()) {
                "$titlePart [${track.videoId}].m4a"
            } else {
                "$titlePart - $artistPart [${track.videoId}].m4a"
            }
            val values = ContentValues().apply {
                put(MediaStore.Audio.Media.DISPLAY_NAME, displayName)
                put(MediaStore.Audio.Media.TITLE, track.title)
                put(MediaStore.Audio.Media.ARTIST, track.artist)
                put(MediaStore.Audio.Media.MIME_TYPE, "audio/mp4")
                put(MediaStore.Audio.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MUSIC}/AuraWave")
                put(MediaStore.Audio.Media.IS_PENDING, 1)
            }
            val resolver = context.contentResolver
            val itemUri = resolver.insert(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, values) ?: return
            resolver.openOutputStream(itemUri)?.use { out ->
                sourceFile.inputStream().use { input -> input.copyTo(out) }
            }
            values.clear()
            values.put(MediaStore.Audio.Media.IS_PENDING, 0)
            resolver.update(itemUri, values, null, null)
        }
    }

    private fun deleteFromPhoneMusicStorage(videoId: String) {
        runCatching {
            val resolver = context.contentResolver
            val selection = "${MediaStore.Audio.Media.DISPLAY_NAME} LIKE ?"
            val args = arrayOf("%[$videoId]%")
            resolver.delete(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, selection, args)
        }
    }

    private fun persistVault(summary: VaultSummary) {
        scope.launch(Dispatchers.IO) { runCatching { vault.save(summary) } }
    }

    fun close() {
        handler.removeCallbacks(tick)
        player?.removeListener(listener)
        MediaController.releaseFuture(future)
        scope.cancel()
    }
}
