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
 * Hardened Application-scoped Android audio controller:
 * - Full queue owned by `PlaybackService` (`setMediaItems`) so Lock Screen, Notification,
 *   and Bluetooth Next/Prev work natively and survive screen rotations
 * - Battery-safe 100ms ticker that runs ONLY while `isPlaying == true`
 * - Automatic 2-attempt retry with Innertube client rotation on playback errors + auto-skip
 * - Shuffle & Repeat (`OFF` / `ALL` / `ONE`) wired directly to Media3
 */
class DeviceController(context: Context) : AuraWaveController {
    private val appContext = context.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mutablePlayback = MutableStateFlow(PlaybackState())
    private val mutablePositionSec = MutableStateFlow(0.0)
    val positionSec = mutablePositionSec.asStateFlow()
    private val mutableLibrary = MutableStateFlow(VaultSummary())
    private val mutableLyrics = MutableStateFlow<List<LyricLine>>(emptyList())
    val lyrics = mutableLyrics.asStateFlow()
    private val mutableLyricsLoading = MutableStateFlow(false)
    val lyricsLoading = mutableLyricsLoading.asStateFlow()
    private val mutableChart = MutableStateFlow<List<Track>>(emptyList())
    val chart = mutableChart.asStateFlow()
    private val mutableChartSource = MutableStateFlow(ChartKind.DOMESTIC.id)
    val chartSource = mutableChartSource.asStateFlow()
    private val mutableChartLoading = MutableStateFlow(false)
    val chartLoading = mutableChartLoading.asStateFlow()
    private val mutableSmartPlaylists = MutableStateFlow<List<SmartPlaylist>>(emptyList())
    val smartPlaylists = mutableSmartPlaylists.asStateFlow()
    private val mutableSmartRefreshing = MutableStateFlow(false)
    val smartRefreshing = mutableSmartRefreshing.asStateFlow()
    private val mutableDownloading = MutableStateFlow<Set<String>>(emptySet())
    val downloading = mutableDownloading.asStateFlow()

    private val lyricsByTrack: MutableMap<String, List<LyricLine>> = java.util.Collections.synchronizedMap(
        object : LinkedHashMap<String, List<LyricLine>>(256, 0.75f, true) {
            override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, List<LyricLine>>?): Boolean =
                size > 256
        }
    )
    private val lyricRequests: MutableSet<String> = java.util.Collections.synchronizedSet(mutableSetOf())
    override val playback = mutablePlayback.asStateFlow()
    override val library = mutableLibrary.asStateFlow()

    private val tracks = linkedMapOf<String, Track>()
    private val retryCounts = mutableMapOf<String, Int>()
    private var player: MediaController? = null

    private val future = MediaController.Builder(
        appContext,
        SessionToken(appContext, ComponentName(appContext, PlaybackService::class.java))
    ).buildAsync()
    private val handler = Handler(Looper.getMainLooper())
    private val directory = File(appContext.filesDir, "offline_audio")
    private val vault = EncryptedVault(File(appContext.filesDir, "vault/aurawave_vault.enc"))

    // Battery-safe ticker: ONLY updates isolated `positionSec` flow while playing (0 root UI recompositions!)
    private val tick = object : Runnable {
        override fun run() {
            val p = player
            if (p != null && p.isPlaying) {
                updatePositionOnly()
                handler.postDelayed(this, 120)
            }
        }
    }

    private fun syncTicker(playing: Boolean) {
        handler.removeCallbacks(tick)
        if (playing) {
            handler.postDelayed(tick, 120)
        }
    }

    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) {
            updatePlayback()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            syncTicker(isPlaying)
            updatePlayback()
        }

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val id = mediaItem?.mediaId
            val transitioned = if (id != null) tracks[id] else null
            if (transitioned != null) {
                recordRecentTrack(transitioned)
                ensureLyricsLoaded(transitioned, isCurrent = true)
                // Pre-fetch next track lyrics in queue
                val p = player
                if (p != null && p.hasNextMediaItem()) {
                    val nextIdx = p.nextMediaItemIndex
                    if (nextIdx in 0 until p.mediaItemCount) {
                        val nextId = p.getMediaItemAt(nextIdx).mediaId
                        tracks[nextId]?.let { ensureLyricsLoaded(it, isCurrent = false) }
                    }
                }
            }
            updatePlayback()
        }

        override fun onPlaybackStateChanged(playbackState: Int) {
            if (playbackState == Player.STATE_READY) {
                player?.currentMediaItem?.mediaId?.let { retryCounts.remove(it) }
            }
            updatePlayback()
        }

        override fun onPlayerError(error: PlaybackException) {
            val p = player ?: return
            val mediaId = p.currentMediaItem?.mediaId ?: mutablePlayback.value.track?.videoId
            if (mediaId != null) {
                YouTubeMusicClient.invalidateCachedStream(mediaId, penalizeClient = true)
                val attempt = (retryCounts[mediaId] ?: 0) + 1
                if (attempt <= 2) {
                    retryCounts[mediaId] = attempt
                    val resumePos = p.currentPosition.coerceAtLeast(0L)
                    Toast.makeText(
                        appContext,
                        "Đang xoay vòng client & thử lại luồng phát ($attempt/2)...",
                        Toast.LENGTH_SHORT
                    ).show()
                    scope.launch {
                        delay(350L * attempt)
                        p.seekTo(p.currentMediaItemIndex, resumePos)
                        p.prepare()
                        p.play()
                    }
                    return
                }
                retryCounts.remove(mediaId)
            }

            val detail = mediaId?.let(YouTubeMusicClient::lastErrorFor) ?: error.errorCodeName
            if (p.hasNextMediaItem()) {
                Toast.makeText(
                    appContext,
                    "Không phát được bài này ($detail) — tự chuyển sang bài kế tiếp",
                    Toast.LENGTH_LONG
                ).show()
                p.seekToNextMediaItem()
                p.prepare()
                p.play()
            } else {
                Toast.makeText(
                    appContext,
                    "Lỗi phát nhạc: $detail",
                    Toast.LENGTH_LONG
                ).show()
            }
            updatePlayback()
        }
    }

    init {
        future.addListener({
            runCatching { future.get() }.getOrNull()?.let {
                player = it
                it.addListener(listener)
                syncTicker(it.isPlaying)
                updatePlayback()
            }
        }, appContext.mainExecutor)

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
            val chartTracks = loadChartForKind(ChartKind.DOMESTIC, forceRefresh = false)
            mutableChart.value = chartTracks
            refreshSmartPlaylists()
        }
    }

    private suspend fun loadChartForKind(kind: ChartKind, forceRefresh: Boolean): List<Track> {
        return SpotifyChartClient.fetchChart(kind, forceRefresh).map { ct ->
            val localFile = findOfflineFile(ct.videoId)
            val merged = if (localFile != null) {
                ct.copy(isCachedOffline = true, mediaUri = Uri.fromFile(localFile).toString())
            } else ct
            tracks[merged.videoId] = merged
            merged
        }
    }

    fun selectChartSource(sourceId: String, forceRefresh: Boolean = false) {
        val kind = ChartKind.fromId(sourceId)
        if (!forceRefresh && mutableChartSource.value == kind.id && mutableChart.value.isNotEmpty()) return
        mutableChartSource.value = kind.id
        scope.launch {
            mutableChartLoading.value = true
            try {
                mutableChart.value = loadChartForKind(kind, forceRefresh)
            } finally {
                mutableChartLoading.value = false
            }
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
            else reader.setDataSource(appContext, uri)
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
                    appContext.contentResolver.openInputStream(uri)?.use { input ->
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
                Toast.makeText(appContext, "Đã thêm \"${imported.title}\" vào Offline", Toast.LENGTH_SHORT).show()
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
            try {
                val lines = LrcLibClient.find(track)
                if (lines.isNotEmpty()) {
                    lyricsByTrack[track.videoId] = lines
                }
                if (mutablePlayback.value.track?.videoId == track.videoId) {
                    mutableLyrics.value = lines
                    mutableLyricsLoading.value = false
                }
            } finally {
                lyricRequests.remove(track.videoId)
            }
        }
    }

    private fun recordRecentTrack(track: Track) {
        val old = mutableLibrary.value
        if (old.recent.firstOrNull()?.videoId == track.videoId) return
        val updatedRecent = (listOf(track) + old.recent.filterNot { it.videoId == track.videoId }).take(50)
        mutableLibrary.value = old.copy(recent = updatedRecent)
        persistVault(mutableLibrary.value)
    }

    private fun repeatModeToInt(playerRepeat: Int): Int = when (playerRepeat) {
        Player.REPEAT_MODE_ALL -> 1
        Player.REPEAT_MODE_ONE -> 2
        else -> 0
    }

    private fun updatePositionOnly() {
        val p = player ?: return
        val pos = p.currentPosition.coerceAtLeast(0) / 1000.0
        mutablePositionSec.value = pos
        val dur = p.duration.coerceAtLeast(0) / 1000.0
        val cur = mutablePlayback.value
        if (dur > 0.0 && kotlin.math.abs(dur - cur.durationSec) > 0.5) {
            mutablePlayback.value = cur.copy(durationSec = dur)
        }
    }

    private fun updatePlayback() {
        val p = player ?: return
        val mediaId = p.currentMediaItem?.mediaId
        val track = (if (mediaId != null) tracks[mediaId] else null) ?: mutablePlayback.value.track
        if (track != null && track.videoId !in lyricsByTrack) {
            ensureLyricsLoaded(track, isCurrent = true)
        } else if (track != null) {
            val cachedLines = lyricsByTrack[track.videoId].orEmpty()
            if (mutableLyrics.value !== cachedLines) {
                mutableLyrics.value = cachedLines
            }
            if (mutableLyricsLoading.value) {
                mutableLyricsLoading.value = false
            }
        }
        val pos = p.currentPosition.coerceAtLeast(0) / 1000.0
        mutablePositionSec.value = pos
        val dur = p.duration.coerceAtLeast(0) / 1000.0
        val effDur = if (dur > 0.0) dur else (track?.durationSec?.toDouble() ?: 0.0)
        val nextShuffle = p.shuffleModeEnabled
        val nextRepeat = repeatModeToInt(p.repeatMode)
        val prev = mutablePlayback.value
        if (
            prev.track != track ||
            prev.playing != p.isPlaying ||
            kotlin.math.abs(prev.durationSec - effDur) > 0.25 ||
            prev.shuffle != nextShuffle ||
            prev.repeatMode != nextRepeat
        ) {
            mutablePlayback.value = PlaybackState(
                track = track,
                playing = p.isPlaying,
                positionSec = pos,
                durationSec = effDur,
                shuffle = nextShuffle,
                repeatMode = nextRepeat
            )
        }
    }

    fun importLyrics(uri: Uri) {
        val id = mutablePlayback.value.track?.videoId ?: return
        scope.launch {
            val lines = withContext(Dispatchers.IO) {
                runCatching {
                    appContext.contentResolver.openInputStream(uri)?.bufferedReader(Charsets.UTF_8)
                        ?.use { LrcParser.parse(it.readText()) }.orEmpty()
                }.getOrDefault(emptyList())
            }
            lyricsByTrack[id] = lines
            updatePlayback()
        }
    }

    private fun buildMediaItem(itemTrack: Track): MediaItem {
        val localFile = findOfflineFile(itemTrack.videoId)
        val uri = when {
            localFile != null -> Uri.fromFile(localFile)
            itemTrack.mediaUri.startsWith("file://") || itemTrack.mediaUri.startsWith("content://") ->
                Uri.parse(itemTrack.mediaUri)
            else -> Uri.parse("aurawave://track/${itemTrack.videoId}")
        }
        val meta = MediaMetadata.Builder()
            .setTitle(itemTrack.title)
            .setArtist(itemTrack.artist)
            .setAlbumTitle(itemTrack.album)
            .apply {
                if (itemTrack.coverUrl.isNotBlank()) setArtworkUri(Uri.parse(itemTrack.coverUrl))
            }
            .build()
        return MediaItem.Builder()
            .setMediaId(itemTrack.videoId)
            .setUri(uri)
            .setMediaMetadata(meta)
            .build()
    }

    override fun playTrack(track: Track, queue: List<Track>) {
        tracks[track.videoId] = track
        val list = queue.ifEmpty { listOf(track) }.distinctBy { it.videoId }
        list.forEach { tracks[it.videoId] = it }
        val startIndex = list.indexOfFirst { it.videoId == track.videoId }.coerceAtLeast(0)

        retryCounts.remove(track.videoId)
        val prevState = mutablePlayback.value
        mutablePositionSec.value = 0.0
        mutablePlayback.value = prevState.copy(
            track = track,
            playing = false,
            positionSec = 0.0,
            durationSec = track.durationSec.toDouble()
        )
        recordRecentTrack(track)
        ensureLyricsLoaded(track, isCurrent = true)
        list.getOrNull(startIndex + 1)?.let { nextTrack ->
            ensureLyricsLoaded(nextTrack, isCurrent = false)
            // Also pre-resolve next track stream URL in background for instant transition
            scope.launch(Dispatchers.IO) {
                if (findOfflineFile(nextTrack.videoId) == null) {
                    YouTubeMusicClient.resolveStreamBlocking(nextTrack.videoId)
                }
            }
        }

        scope.launch {
            // Fixed while-loop: exits immediately as soon as MediaController binds (~40-80ms)!
            var p = player
            var attempts = 0
            while (p == null && attempts < 40) {
                delay(60)
                p = player
                attempts++
            }
            val activePlayer = p ?: run {
                Toast.makeText(appContext, "Đang khởi động trình phát nhạc, vui lòng chạm lại", Toast.LENGTH_SHORT).show()
                return@launch
            }

            // Push the FULL queue into PlaybackService so Lock Screen & Notification Next/Prev work natively!
            val mediaItems = list.map(::buildMediaItem)
            activePlayer.setMediaItems(mediaItems, startIndex, 0L)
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
        val p = player ?: return
        if (p.hasNextMediaItem()) {
            p.seekToNextMediaItem()
        } else if (p.mediaItemCount > 0) {
            p.seekTo(0, 0L)
        }
        p.play()
        updatePlayback()
    }

    override fun skipPrev() {
        val p = player ?: return
        if (p.currentPosition > 3000) {
            p.seekTo(0)
            updatePlayback()
            return
        }
        if (p.hasPreviousMediaItem()) {
            p.seekToPreviousMediaItem()
        } else if (p.mediaItemCount > 0) {
            p.seekTo(p.mediaItemCount - 1, 0L)
        }
        p.play()
        updatePlayback()
    }

    override fun toggleShuffle() {
        val p = player ?: return
        p.shuffleModeEnabled = !p.shuffleModeEnabled
        updatePlayback()
    }

    override fun cycleRepeat() {
        val p = player ?: return
        p.repeatMode = when (p.repeatMode) {
            Player.REPEAT_MODE_OFF -> Player.REPEAT_MODE_ALL
            Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ONE
            else -> Player.REPEAT_MODE_OFF
        }
        updatePlayback()
    }

    override fun instantSearch(query: String): Flow<SearchSuggestionState> = flow {
        val trimmed = query.trim()
        val local = LocalSearch.search(trimmed, tracks.values.toList())
        emit(local)
        if (trimmed.isEmpty()) return@flow

        delay(130)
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
        Toast.makeText(appContext, "Đang tải \"${track.title}\" về bộ nhớ máy...", Toast.LENGTH_SHORT).show()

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
                Toast.makeText(appContext, "Đã lưu vào Music/AuraWave (Offline 0ms)", Toast.LENGTH_SHORT).show()
            } else {
                val err = YouTubeMusicClient.lastErrorFor(track.videoId)
                Toast.makeText(
                    appContext,
                    if (err != null) "Tải thất bại ($err)" else "Không tải được \"${track.title}\". Vui lòng thử lại.",
                    Toast.LENGTH_LONG
                ).show()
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
            Toast.makeText(appContext, "Đã xóa \"${track.title}\" khỏi bộ nhớ điện thoại", Toast.LENGTH_SHORT).show()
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
            val resolver = appContext.contentResolver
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
            val resolver = appContext.contentResolver
            val selection = "${MediaStore.Audio.Media.DISPLAY_NAME} LIKE ?"
            val args = arrayOf("%[$videoId]%")
            resolver.delete(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, selection, args)
        }
    }

    private fun persistVault(summary: VaultSummary) {
        scope.launch(Dispatchers.IO) { runCatching { vault.save(summary) } }
    }
}
