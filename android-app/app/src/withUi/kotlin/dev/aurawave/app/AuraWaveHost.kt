package dev.aurawave.app

import androidx.compose.runtime.*
import dev.aurawave.core.Track as CoreTrack
import dev.aurawave.ui.*
import dev.aurawave.ui.Track as UiTrack

private fun CoreTrack.toUi() = UiTrack(
    videoId = videoId,
    title = title,
    artist = artist,
    album = album,
    durationSec = durationSec,
    coverUrl = coverUrl,
    isCachedOffline = isCachedOffline,
    isVerified = isVerified || dev.aurawave.core.VerifiedMusicRegistry.isVerified(artist, album),
    chartRank = chartRank,
    rankChange = rankChange,
    dailyStreams = dailyStreams,
    totalStreams = totalStreams
)

@Composable
fun AuraWaveHost(
    controller: DeviceController,
    updater: AppUpdater? = null,
    onImportAudio: () -> Unit = {},
    onImportLyrics: () -> Unit = {}
) {
    val library by controller.library.collectAsState()
    val playback by controller.playback.collectAsState()
    val lyrics by controller.lyrics.collectAsState()
    val lyricsLoading by controller.lyricsLoading.collectAsState()
    val chart by controller.chart.collectAsState()
    val chartSource by controller.chartSource.collectAsState()
    val chartLoading by controller.chartLoading.collectAsState()
    val smartPlaylists by controller.smartPlaylists.collectAsState()
    val smartRefreshing by controller.smartRefreshing.collectAsState()
    val downloadingIds by controller.downloading.collectAsState()
    val updateState = updater?.update?.collectAsState()?.value
    var searchText by remember { mutableStateOf("") }
    val results by remember(searchText, library) { controller.instantSearch(searchText) }
        .collectAsState(initial = dev.aurawave.core.SearchSuggestionState(searchText))
    val all = remember(library, results.tracks, chart, smartPlaylists) {
        (library.offline + library.favorites + library.recent + results.tracks + chart + smartPlaylists.flatMap { it.tracks }).distinctBy { it.videoId }
    }
    fun resolve(track: UiTrack) = all.firstOrNull { it.videoId == track.videoId }

    val actions = remember(controller, updater, all) {
        object : ScreenActions {
            override fun playTrack(track: UiTrack, queue: List<UiTrack>) {
                val item = resolve(track) ?: return
                controller.playTrack(item, queue.mapNotNull(::resolve))
            }
            override fun togglePlay() = controller.togglePlay()
            override fun seekTo(sec: Double) = controller.seekTo(sec)
            override fun skipNext() = controller.skipNext()
            override fun skipPrev() = controller.skipPrev()
            override fun toggleShuffle() = controller.toggleShuffle()
            override fun cycleRepeat() = controller.cycleRepeat()
            override fun search(query: String) { searchText = query }
            override fun downloadOffline(track: UiTrack) { resolve(track)?.let(controller::downloadOffline) }
            override fun deleteOffline(track: UiTrack) { resolve(track)?.let(controller::deleteOffline) }
            override fun toggleFavorite(track: UiTrack) { resolve(track)?.let(controller::toggleFavorite) }
            override fun importAudio() = onImportAudio()
            override fun importLyrics() = onImportLyrics()
            override fun checkUpdate() { updater?.checkForUpdate(showUpToDateToast = true) }
            override fun installUpdate() { updater?.downloadAndInstall() }
            override fun dismissUpdate() { updater?.dismiss() }
            override fun refreshSmartPlaylists() { controller.refreshSmartPlaylists() }
            override fun selectChartSource(sourceId: String, forceRefresh: Boolean) {
                controller.selectChartSource(sourceId, forceRefresh)
            }
        }
    }

    val tastePool = remember(smartPlaylists, library.favorites, library.recent, chart) {
        (smartPlaylists.flatMap { it.tracks } + library.favorites + library.recent + chart.take(25))
            .distinctBy { it.videoId }
            .take(100)
            .map { it.toUi() }
    }
    val trendingUi = remember(chart) { chart.map { it.toUi() } }
    val smartPlaylistsUi = remember(smartPlaylists) {
        smartPlaylists.map { sp ->
            SmartPlaylistUi(
                id = sp.id,
                title = sp.title,
                subtitle = sp.subtitle,
                badge = sp.badge,
                accentHex = sp.accentHex,
                tracks = sp.tracks.map { it.toUi() }
            )
        }
    }
    val lyricsUi = remember(lyrics) { lyrics.map { dev.aurawave.ui.LyricLine(it.timeSec, it.text) } }
    val vaultUi = remember(library) {
        VaultSummary(
            library.favorites.map { it.toUi() },
            library.offline.map { it.toUi() },
            library.recent.map { it.toUi() }
        )
    }

    AuraWaveScreen(
        ScreenState(
            current = playback.track?.toUi(),
            playing = playback.playing,
            positionSec = playback.positionSec,
            positionFlow = controller.positionSec,
            durationSec = playback.durationSec,
            shuffle = playback.shuffle,
            repeatMode = playback.repeatMode,
            lyrics = lyricsUi,
            lyricsLoading = lyricsLoading,
            trendingVn = trendingUi,
            chartSource = chartSource,
            chartLoading = chartLoading,
            taste = tastePool,
            smartPlaylists = smartPlaylistsUi,
            smartRefreshing = smartRefreshing,
            home = listOf(TasteSection("Lưu sẵn trên thiết bị", vaultUi.offline)),
            search = SearchSuggestionState(searchText, results.tracks.map { it.toUi() }, results.keywords),
            vault = vaultUi,
            downloadingIds = downloadingIds,
            appVersion = updater?.currentVersion ?: BuildConfig.VERSION_NAME,
            updatePrompt = updateState?.let {
                UpdatePromptState(it.latestVersion, it.notes, it.downloading, it.progressPct)
            }
        ),
        actions
    )
}
