package dev.aurawave.app

import android.content.ComponentName
import android.content.Context
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import dev.aurawave.core.*
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.*
import java.io.File
import java.util.UUID

/** Plays audio explicitly selected from the device and keeps imported copies available offline. */
class DeviceController(private val context: Context) : AuraWaveController {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mutablePlayback = MutableStateFlow(PlaybackState())
    private val mutableLibrary = MutableStateFlow(VaultSummary())
    private val mutableLyrics = MutableStateFlow<List<LyricLine>>(emptyList())
    val lyrics = mutableLyrics.asStateFlow()
    private val mutableChart = MutableStateFlow<List<Track>>(emptyList())
    val chart = mutableChart.asStateFlow()
    private val lyricsByTrack = mutableMapOf<String, List<LyricLine>>()
    private val lyricRequests = mutableSetOf<String>()
    override val playback = mutablePlayback.asStateFlow()
    override val library = mutableLibrary.asStateFlow()
    private val tracks = linkedMapOf<String, Track>()
    private var player: MediaController? = null
    private val future = MediaController.Builder(context, SessionToken(context,
        ComponentName(context, PlaybackService::class.java))).buildAsync()
    private val handler = Handler(Looper.getMainLooper())
    private val directory = File(context.filesDir, "offline_audio")
    private val vault = EncryptedVault(File(context.filesDir, "vault/aurawave_vault.enc"))
    private val tick = object : Runnable {
        override fun run() {
            if (player?.isPlaying == true) updatePlayback()
            handler.postDelayed(this, 500)
        }
    }
    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) { updatePlayback() }
    }
    init {
        scope.launch {
            val chartTracks = ChartMetadataClient.vietnam()
            chartTracks.forEach { tracks[it.videoId] = it }
            mutableChart.value = chartTracks
        }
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
            mutableLibrary.value = mutableLibrary.value.copy(
                favorites = restored.favorites,
                recent = restored.recent
            )
            val saved = withContext(Dispatchers.IO) {
                directory.listFiles()?.filter { it.isFile && !it.name.endsWith(".part") }
                    ?.mapNotNull { file -> readTrack(Uri.fromFile(file), file.nameWithoutExtension, true) }
                    .orEmpty()
            }
            saved.forEach { tracks[it.videoId] = it }
            publishLibrary()
        }
    }
    private fun readTrack(uri: Uri, id: String, cached: Boolean): Track? {
        val reader = MediaMetadataRetriever()
        return try {
            if (uri.scheme == "file") reader.setDataSource(uri.path)
            else reader.setDataSource(context, uri)
            fun field(key: Int) = reader.extractMetadata(key).orEmpty()
            Track(id, field(MediaMetadataRetriever.METADATA_KEY_TITLE).ifBlank { uri.lastPathSegment.orEmpty() },
                field(MediaMetadataRetriever.METADATA_KEY_ARTIST).ifBlank { "Unknown Artist" },
                field(MediaMetadataRetriever.METADATA_KEY_ALBUM),
                (field(MediaMetadataRetriever.METADATA_KEY_DURATION).toLongOrNull() ?: 0L).div(1000).toInt(),
                "", cached, uri.toString())
        } catch (_: Exception) { null } finally { runCatching { reader.release() } }
    }
    fun importAudio(uri: Uri) {
        scope.launch {
            val imported = withContext(Dispatchers.IO) {
                val id = UUID.randomUUID().toString()
                val source = readTrack(uri, id, false) ?: return@withContext null
                directory.mkdirs()
                val file = File(directory, "$id.audio")
                val part = File(directory, "$id.part")
                try {
                    context.contentResolver.openInputStream(uri)?.use { input ->
                        part.outputStream().use { input.copyTo(it) }
                    } ?: return@withContext null
                    if (!part.renameTo(file)) { part.delete(); return@withContext null }
                    source.copy(isCachedOffline = true, mediaUri = Uri.fromFile(file).toString())
                } catch (_: Exception) { part.delete(); null }
            }
            if (imported != null) {
                tracks[imported.videoId] = imported
                publishLibrary()
            }
        }
    }
    private fun publishLibrary() {
        val old = mutableLibrary.value
        mutableLibrary.value = old.copy(offline = tracks.values.filter { it.isCachedOffline })
    }
    private fun updatePlayback() {
        val p = player ?: return
        val track = tracks[p.currentMediaItem?.mediaId]
        if (track != null && track.videoId !in lyricsByTrack && lyricRequests.add(track.videoId)) {
            scope.launch {
                val lines = LrcLibClient.find(track)
                if (track.videoId !in lyricsByTrack) lyricsByTrack[track.videoId] = lines
                updatePlayback()
            }
        }
        mutableLyrics.value = lyricsByTrack[track?.videoId].orEmpty()
        mutablePlayback.value = PlaybackState(track, p.isPlaying,
            p.currentPosition.coerceAtLeast(0) / 1000.0, p.duration.coerceAtLeast(0) / 1000.0)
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
        if (track.mediaUri.isBlank()) {
            android.widget.Toast.makeText(context, "Bài hát chưa có nguồn phát được cấp phép", android.widget.Toast.LENGTH_SHORT).show()
            return
        }
        val p = player ?: return
        val list = queue.filter { it.mediaUri.isNotBlank() }.ifEmpty { listOf(track) }.distinctBy { it.videoId }
        list.forEach { tracks[it.videoId] = it }
        val items = list.map {
            MediaItem.Builder().setMediaId(it.videoId).setUri(it.mediaUri)
                .setMediaMetadata(MediaMetadata.Builder().setTitle(it.title).setArtist(it.artist).build()).build()
        }
        p.setMediaItems(items, list.indexOfFirst { it.videoId == track.videoId }.coerceAtLeast(0), 0)
        p.prepare()
        p.play()
        val old = mutableLibrary.value
        val updated = old.copy(recent = (listOf(track) + old.recent.filterNot { it.videoId == track.videoId }).take(50))
        mutableLibrary.value = updated
        persistVault(updated)
        updatePlayback()
    }
    override fun togglePlay() { player?.let { if (it.isPlaying) it.pause() else it.play() } }
    override fun seekTo(sec: Double) { player?.seekTo((sec.coerceAtLeast(0.0) * 1000).toLong()) }
    override fun skipNext() { player?.seekToNextMediaItem() }
    override fun skipPrev() { player?.seekToPreviousMediaItem() }
    override fun instantSearch(query: String): Flow<SearchSuggestionState> =
        flowOf(LocalSearch.search(query, tracks.values.toList()))
    override fun toggleFavorite(track: Track) {
        val old = mutableLibrary.value
        val favorites = if (old.favorites.any { it.videoId == track.videoId })
            old.favorites.filterNot { it.videoId == track.videoId } else listOf(track) + old.favorites
        val updated = old.copy(favorites = favorites)
        mutableLibrary.value = updated
        persistVault(updated)
    }
    override fun downloadOffline(track: Track) {
        if (track.isCachedOffline) return
        if (track.mediaUri.isBlank()) {
            android.widget.Toast.makeText(context, "Chưa có nguồn tải Offline cho bài hát này", android.widget.Toast.LENGTH_SHORT).show()
            return
        }
        importAudio(Uri.parse(track.mediaUri))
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
