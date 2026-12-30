package dev.aurawave.ui

import android.animation.ValueAnimator
import androidx.activity.compose.BackHandler
import androidx.compose.animation.*
import androidx.compose.animation.core.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import dev.aurawave.designsystem.AuraWaveTheme
import dev.aurawave.designsystem.GlassSurface
import dev.aurawave.designsystem.LiquidDockSurface
import dev.aurawave.designsystem.LiveEqualizerBars
import dev.aurawave.designsystem.MinimalGlassTokens as T
import dev.aurawave.designsystem.liquidClickable
import kotlinx.coroutines.delay

data class Track(
    val videoId: String,
    val title: String,
    val artist: String,
    val album: String,
    val durationSec: Int,
    val coverUrl: String,
    val isCachedOffline: Boolean,
    val isVerified: Boolean = false,
    val chartRank: Int? = null,
    val rankChange: String? = null,
    val dailyStreams: Long? = null,
    val totalStreams: Long? = null
)
data class LyricLine(val timeSec: Double, val text: String)
data class TasteSection(val title: String, val tracks: List<Track>)
data class SmartPlaylistUi(
    val id: String,
    val title: String,
    val subtitle: String,
    val badge: String,
    val accentHex: Long,
    val tracks: List<Track>
)
data class VaultSummary(val favorites: List<Track>, val offline: List<Track>, val recent: List<Track>)
data class SearchSuggestionState(val query: String = "", val tracks: List<Track> = emptyList(), val keywords: List<String> = emptyList())
data class UpdatePromptState(
    val latestVersion: String,
    val notes: String,
    val downloading: Boolean = false,
    val progressPct: Int = 0
)
data class ScreenState(
    val current: Track? = null,
    val playing: Boolean = false,
    val positionSec: Double = 0.0,
    val durationSec: Double = 0.0,
    val shuffle: Boolean = false,
    val repeatMode: Int = 0,
    val home: List<TasteSection> = emptyList(),
    val lyrics: List<LyricLine> = emptyList(),
    val lyricsLoading: Boolean = false,
    val search: SearchSuggestionState = SearchSuggestionState(),
    val vault: VaultSummary = VaultSummary(emptyList(), emptyList(), emptyList()),
    val trendingVn: List<Track> = emptyList(),
    val chartSource: String = "spotify-vn",
    val chartLoading: Boolean = false,
    val taste: List<Track> = emptyList(),
    val smartPlaylists: List<SmartPlaylistUi> = emptyList(),
    val smartRefreshing: Boolean = false,
    val downloadingIds: Set<String> = emptySet(),
    val appVersion: String = "3.10",
    val updatePrompt: UpdatePromptState? = null
)

interface ScreenActions {
    fun playTrack(track: Track, queue: List<Track>)
    fun togglePlay()
    fun seekTo(sec: Double)
    fun skipNext()
    fun skipPrev()
    fun toggleShuffle() {}
    fun cycleRepeat() {}
    fun search(query: String)
    fun downloadOffline(track: Track)
    fun deleteOffline(track: Track) {}
    fun toggleFavorite(track: Track)
    fun importAudio() {}
    fun importLyrics() {}
    fun checkUpdate() {}
    fun installUpdate() {}
    fun dismissUpdate() {}
    fun refreshSmartPlaylists() {}
    fun selectChartSource(sourceId: String, forceRefresh: Boolean = false) {}
}

private fun formatSpotifyStreams(n: Long): String {
    return when {
        n >= 1_000_000_000L -> String.format(java.util.Locale.US, "%.2fB", n / 1_000_000_000.0)
        n >= 1_000_000L -> String.format(java.util.Locale.US, "%.1fM", n / 1_000_000.0)
        n >= 1_000L -> String.format(java.util.Locale.US, "%,d", n)
        else -> n.toString()
    }
}

private enum class Page { HOME, PLAYER, LYRICS, SEARCH, LIBRARY, SMART_PLAYLIST }

private fun formatDuration(sec: Double): String {
    val total = sec.toInt().coerceAtLeast(0)
    val m = total / 60
    val s = total % 60
    return "$m:${s.toString().padStart(2, '0')}"
}

@Composable
fun AuraWaveScreen(state: ScreenState, actions: ScreenActions) {
    var page by remember { mutableStateOf(Page.HOME) }
    var lastTab by remember { mutableStateOf(Page.HOME) }
    var homeFilter by remember { mutableStateOf(0) }
    var libraryTab by remember { mutableStateOf(0) }
    var selectedSmartId by remember { mutableStateOf<String?>(null) }

    // Native Android 3-button Back & edge Swipe-Back gesture handler
    BackHandler(enabled = page != Page.HOME) {
        when (page) {
            Page.LYRICS -> page = Page.PLAYER
            Page.PLAYER -> page = lastTab
            Page.SMART_PLAYLIST -> { lastTab = Page.HOME; page = Page.HOME }
            Page.SEARCH -> {
                if (state.search.query.isNotBlank()) actions.search("")
                else { lastTab = Page.HOME; page = Page.HOME }
            }
            Page.LIBRARY -> { lastTab = Page.HOME; page = Page.HOME }
            Page.HOME -> Unit
        }
    }

    val targetOrb1 = when (page) {
        Page.HOME -> Color(0xFFE11D48)
        Page.PLAYER -> Color(0xFFF97316)
        Page.LYRICS -> Color(0xFFE11D48)
        Page.SEARCH -> Color(0xFF38BDF8)
        Page.LIBRARY -> Color(0xFF6366F1)
        Page.SMART_PLAYLIST -> Color(0xFF10B981)
    }
    val targetOrb2 = when (page) {
        Page.HOME -> Color(0xFF38BDF8)
        Page.PLAYER -> Color(0xFFE11D48)
        Page.LYRICS -> Color(0xFFF59E0B)
        Page.SEARCH -> Color(0xFF8B5CF6)
        Page.LIBRARY -> Color(0xFF14B8A6)
        Page.SMART_PLAYLIST -> Color(0xFF6366F1)
    }
    val targetOrb3 = when (page) {
        Page.HOME -> Color(0xFF5EEAD4)
        Page.PLAYER -> Color(0xFF6366F1)
        Page.LYRICS -> Color(0xFF7C3AED)
        Page.SEARCH -> Color(0xFF5EEAD4)
        Page.LIBRARY -> Color(0xFFE11D48)
        Page.SMART_PLAYLIST -> Color(0xFFFB5870)
    }

    val orb1 by animateColorAsState(targetOrb1, tween(560, easing = FastOutSlowInEasing), label = "orb1")
    val orb2 by animateColorAsState(targetOrb2, tween(560, easing = FastOutSlowInEasing), label = "orb2")
    val orb3 by animateColorAsState(targetOrb3, tween(560, easing = FastOutSlowInEasing), label = "orb3")

    AuraWaveTheme {
        Box(Modifier.fillMaxSize().background(T.BgDeep)) {
            // GPU-composited breathing Apple Music Dynamic Mesh Backdrop (120Hz smooth)
            DynamicLiquidMeshBackdrop(orb1, orb2, orb3, active = state.playing || page == Page.PLAYER || page == Page.LYRICS)

            Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding()) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    AnimatedContent(
                        targetState = page,
                        transitionSpec = {
                            val enteringOverlay = targetState == Page.PLAYER || targetState == Page.LYRICS
                            val leavingOverlay = initialState == Page.PLAYER || initialState == Page.LYRICS
                            when {
                                enteringOverlay && !leavingOverlay -> {
                                    (slideInVertically(spring(dampingRatio = 0.86f, stiffness = 360f)) { it / 4 } + fadeIn(tween(240)))
                                        .togetherWith(fadeOut(tween(180)) + scaleOut(tween(220), targetScale = 0.96f))
                                }
                                !enteringOverlay && leavingOverlay -> {
                                    (fadeIn(tween(220)) + scaleIn(tween(240), initialScale = 0.96f))
                                        .togetherWith(slideOutVertically(tween(220, easing = FastOutSlowInEasing)) { it / 4 } + fadeOut(tween(180)))
                                }
                                else -> {
                                    (fadeIn(tween(220, easing = FastOutSlowInEasing)) + scaleIn(tween(240), initialScale = 0.985f))
                                        .togetherWith(fadeOut(tween(160)))
                                }
                            }
                        },
                        label = "screenTransition"
                    ) { targetPage ->
                        when (targetPage) {
                            Page.HOME -> HomeView(
                                state = state,
                                actions = actions,
                                selectedFilter = homeFilter,
                                onSelectFilter = { homeFilter = it },
                                onOpenSearch = { lastTab = Page.SEARCH; page = Page.SEARCH },
                                onOpenPlayer = { lastTab = Page.HOME; page = Page.PLAYER },
                                onOpenSmartPlaylist = { id ->
                                    selectedSmartId = id
                                    lastTab = Page.SMART_PLAYLIST
                                    page = Page.SMART_PLAYLIST
                                }
                            )
                            Page.SMART_PLAYLIST -> {
                                val sp = state.smartPlaylists.firstOrNull { it.id == selectedSmartId }
                                    ?: state.smartPlaylists.firstOrNull()
                                SmartPlaylistDetailView(
                                    playlist = sp,
                                    state = state,
                                    actions = actions,
                                    onBack = { lastTab = Page.HOME; page = Page.HOME },
                                    onOpenPlayer = { lastTab = Page.SMART_PLAYLIST; page = Page.PLAYER }
                                )
                            }
                            Page.PLAYER -> NowPlayingView(
                                state = state,
                                actions = actions,
                                onClose = { page = lastTab },
                                openLyrics = { page = Page.LYRICS }
                            )
                            Page.LYRICS -> KaraokeView(
                                state = state,
                                actions = actions,
                                onClose = { page = Page.PLAYER }
                            )
                            Page.SEARCH -> SearchView(state = state, actions = actions)
                            Page.LIBRARY -> LibraryView(
                                state = state,
                                actions = actions,
                                selectedTab = libraryTab,
                                onSelectTab = { libraryTab = it },
                                onJumpHome = { lastTab = Page.HOME; page = Page.HOME }
                            )
                        }
                    }
                }

                // Floating Apple iOS 26 Liquid Glass Dock
                AnimatedVisibility(
                    visible = page != Page.PLAYER && page != Page.LYRICS,
                    enter = slideInVertically(spring(0.84f, 420f)) { it } + fadeIn(tween(200)),
                    exit = slideOutVertically(tween(180)) { it } + fadeOut(tween(150))
                ) {
                    Column(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        AnimatedVisibility(
                            visible = state.current != null,
                            enter = fadeIn(tween(220)) + expandVertically(spring(0.82f, 420f)),
                            exit = fadeOut(tween(160)) + shrinkVertically()
                        ) {
                            FloatingMiniPlayer(
                                state = state,
                                toggle = actions::togglePlay,
                                onSkipNext = actions::skipNext,
                                onSkipPrev = actions::skipPrev,
                                open = {
                                    lastTab = page
                                    page = Page.PLAYER
                                }
                            )
                        }
                        FloatingTabDock(
                            selected = if (page == Page.SMART_PLAYLIST) Page.HOME.name else page.name,
                            onSelect = {
                                val next = Page.valueOf(it)
                                if (next == Page.PLAYER) {
                                    lastTab = page
                                } else {
                                    lastTab = next
                                }
                                page = next
                            }
                        )
                    }
                }
            }
            state.updatePrompt?.let { prompt ->
                UpdatePromptOverlay(
                    prompt = prompt,
                    onInstall = actions::installUpdate,
                    onDismiss = actions::dismissUpdate
                )
            }
            LaunchIntro()
        }
    }
}

@Composable
private fun DynamicLiquidMeshBackdrop(orb1: Color, orb2: Color, orb3: Color, active: Boolean) {
    val motionEnabled = remember { ValueAnimator.areAnimatorsEnabled() }
    val infinite = rememberInfiniteTransition(label = "meshDrift")
    val drift by infinite.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(9000, easing = LinearEasing), RepeatMode.Reverse),
        label = "drift"
    )
    val shift = if (motionEnabled && active) (drift - 0.5f) * 34f else 0f

    Canvas(Modifier.fillMaxSize()) {
        val w = size.width
        val h = size.height
        drawRect(T.BgDeep)
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(orb1.copy(alpha = 0.50f), Color.Transparent),
                center = Offset(w * 0.14f + shift, h * 0.10f - shift * 0.5f),
                radius = w * 0.85f
            )
        )
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(orb2.copy(alpha = 0.42f), Color.Transparent),
                center = Offset(w * 0.88f - shift, h * 0.24f + shift * 0.6f),
                radius = w * 0.82f
            )
        )
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(orb3.copy(alpha = 0.26f), Color.Transparent),
                center = Offset(w * 0.45f + shift * 0.7f, h * 0.88f),
                radius = w * 0.90f
            )
        )
    }
}

@Composable
private fun HomeView(
    state: ScreenState,
    actions: ScreenActions,
    selectedFilter: Int,
    onSelectFilter: (Int) -> Unit,
    onOpenSearch: () -> Unit,
    onOpenPlayer: () -> Unit,
    onOpenSmartPlaylist: (String) -> Unit
) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        // Header (Figma v3.0 9:124)
        item {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text("AURAWAVE", color = T.Coral, fontSize = 10.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.8.sp)
                    Text("Nghe ngay", color = T.Pearl, fontSize = 27.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.6).sp)
                }
                GlassSurface(
                    Modifier.size(38.dp).liquidClickable(onClick = onOpenSearch),
                    active = true,
                    cornerRadius = 999.dp
                ) {
                    Icon(Icons.Rounded.Search, "Tìm kiếm", Modifier.align(Alignment.Center).size(18.dp), tint = T.Pearl)
                }
            }
        }

        // Liquid Glass Filter Chips
        item {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("Khám phá", "Thịnh hành", "V-Pop", "Indie").forEachIndexed { idx, label ->
                    GlassChip(label, selectedFilter == idx) {
                        onSelectFilter(idx)
                        if (idx >= 2) {
                            actions.search(label)
                            onOpenSearch()
                        }
                    }
                }
            }
        }

        // Featured Liquid Glass "ĐÀI PHÁT HỢP GU" Hero Card
        item {
            val leadTrack = state.taste.firstOrNull() ?: state.trendingVn.firstOrNull()
            GlassSurface(
                Modifier.fillMaxWidth().liquidClickable {
                    if (leadTrack != null) {
                        actions.playTrack(leadTrack, state.taste.ifEmpty { state.trendingVn })
                        onOpenPlayer()
                    }
                },
                tint = T.Coral,
                cornerRadius = 24.dp
            ) {
                Row(
                    Modifier.fillMaxWidth().padding(14.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(13.dp)
                ) {
                    Artwork(leadTrack?.coverUrl.orEmpty(), Modifier.size(74.dp), corner = 16.dp)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                            Icon(Icons.Rounded.AutoAwesome, null, Modifier.size(12.dp), tint = T.Mint)
                            Text("ĐÀI PHÁT HỢP GU", color = T.Mint, fontSize = 10.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.sp)
                        }
                        Text("Giai điệu hợp gu của bạn", color = T.Pearl, fontSize = 14.5.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            leadTrack?.let { "${it.title} · ${it.artist}" } ?: "Đang tải gợi ý hợp gu...",
                            color = T.Slate,
                            fontSize = 12.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                    GlassSurface(Modifier.size(38.dp), active = true, cornerRadius = 999.dp) {
                        Icon(Icons.Rounded.PlayArrow, "Phát đài hợp gu", Modifier.align(Alignment.Center).size(20.dp), tint = T.Pearl)
                    }
                }
            }
        }

        // Smart Playlists Horizontal Carousel ("Danh sách nhạc thông minh")
        item {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text("Danh sách thông minh", color = T.Pearl, fontSize = 16.sp, fontWeight = FontWeight.Bold)
                    Text("Tự động tạo theo gu nghe & khung giờ", color = T.Slate, fontSize = 11.5.sp)
                }
                GlassSurface(
                    Modifier.liquidClickable(onClick = actions::refreshSmartPlaylists),
                    active = state.smartRefreshing,
                    cornerRadius = 999.dp
                ) {
                    Row(
                        Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Icon(Icons.Rounded.Refresh, "Tạo lại mix", Modifier.size(14.dp), tint = T.Mint)
                        Text(
                            if (state.smartRefreshing) "Đang tạo..." else "Tạo lại",
                            color = T.Pearl,
                            fontSize = 11.5.sp,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                }
            }
        }

        if (state.smartPlaylists.isNotEmpty()) {
            item {
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    state.smartPlaylists.forEach { sp ->
                        SmartPlaylistCard(
                            playlist = sp,
                            onOpen = { onOpenSmartPlaylist(sp.id) },
                            onPlay = {
                                sp.tracks.firstOrNull()?.let { first ->
                                    actions.playTrack(first, sp.tracks)
                                    onOpenPlayer()
                                }
                            }
                        )
                    }
                }
            }
        } else if (state.smartRefreshing) {
            item {
                Text("Đang phân tích gu nghe & tạo danh sách thông minh...", color = T.Slate, fontSize = 12.5.sp)
            }
        }

        // 2-Column Editorial Album Cards
        item {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text("Tuyển chọn cho bạn", color = T.Pearl, fontSize = 16.sp, fontWeight = FontWeight.Bold)
                Text("Xem tất cả", color = T.Coral, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            }
        }

        if (state.taste.isNotEmpty()) {
            item {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    state.taste.take(2).forEach { track ->
                        AlbumCard(
                            track = track,
                            modifier = Modifier.weight(1f),
                            onClick = { actions.playTrack(track, state.taste) }
                        )
                    }
                }
            }
        }

        // Spotify & YouTube Streaming Charts Header + Source Switcher
        item {
            Column(Modifier.fillMaxWidth().padding(top = 2.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        when (state.chartSource) {
                            "spotify-global" -> "BXH Lượt Nghe Spotify Global"
                            "ytmusic-vn" -> "Top 20 YouTube Music VN"
                            else -> "BXH Lượt Nghe Spotify VN"
                        },
                        color = T.Pearl,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold
                    )
                    Text(
                        if (state.chartSource.startsWith("spotify")) "Lượt stream/ngày" else "Chỉ bản gốc",
                        color = T.Mint,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Medium
                    )
                }
                Row(
                    Modifier.horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    listOf(
                        "spotify-vn" to "Spotify VN",
                        "spotify-global" to "Spotify Global",
                        "ytmusic-vn" to "YouTube VN"
                    ).forEach { (srcId, label) ->
                        GlassChip(label, state.chartSource == srcId) {
                            actions.selectChartSource(srcId, false)
                        }
                    }
                    GlassChip(if (state.chartLoading) "Đang tải..." else "Làm mới", false) {
                        actions.selectChartSource(state.chartSource, true)
                    }
                }
            }
        }

        if (state.chartLoading || state.trendingVn.isEmpty()) {
            item {
                Text(
                    if (state.chartSource.startsWith("spotify"))
                        "Đang đồng bộ bảng xếp hạng lượt nghe Spotify..."
                    else
                        "Đang tải bảng xếp hạng YouTube Music...",
                    color = T.Slate,
                    fontSize = 13.sp
                )
            }
        } else {
            itemsIndexed(state.trendingVn.take(20), key = { _, t -> "chart-${state.chartSource}-${t.videoId}" }) { idx, track ->
                val rank = (track.chartRank ?: (idx + 1)).toString().padStart(2, '0')
                TrackRow(
                    track = track,
                    rankPrefix = rank,
                    active = track.videoId == state.current?.videoId,
                    playing = state.playing && track.videoId == state.current?.videoId,
                    liked = state.vault.favorites.any { it.videoId == track.videoId },
                    downloading = track.videoId in state.downloadingIds,
                    onPlay = { actions.playTrack(track, state.trendingVn.take(20)) },
                    onDownload = { actions.downloadOffline(track) },
                    onDelete = { actions.deleteOffline(track) },
                    onLike = { actions.toggleFavorite(track) }
                )
            }
        }
    }
}

@Composable
private fun SmartPlaylistCard(
    playlist: SmartPlaylistUi,
    onOpen: () -> Unit,
    onPlay: () -> Unit
) {
    val accent = Color(playlist.accentHex)
    val leadCover = playlist.tracks.firstOrNull()?.coverUrl.orEmpty()
    GlassSurface(
        Modifier.width(196.dp).liquidClickable(onClick = onOpen),
        tint = accent,
        cornerRadius = 22.dp
    ) {
        Column(
            Modifier.fillMaxWidth().padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Box(Modifier.fillMaxWidth()) {
                Artwork(leadCover, Modifier.size(72.dp), corner = 16.dp)
                GlassSurface(
                    Modifier.align(Alignment.BottomEnd).size(36.dp).liquidClickable(onClick = onPlay),
                    active = true,
                    cornerRadius = 999.dp
                ) {
                    Icon(
                        Icons.Rounded.PlayArrow,
                        "Phát ${playlist.title}",
                        Modifier.align(Alignment.Center).size(20.dp),
                        tint = T.Pearl
                    )
                }
            }
            Box(
                Modifier
                    .clip(RoundedCornerShape(999.dp))
                    .background(accent.copy(alpha = 0.22f))
                    .border(0.75.dp, accent.copy(alpha = 0.45f), RoundedCornerShape(999.dp))
                    .padding(horizontal = 8.dp, vertical = 2.dp)
            ) {
                Text(
                    "${playlist.badge} · ${playlist.tracks.size} bài",
                    color = T.Pearl,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1
                )
            }
            Text(
                playlist.title,
                color = T.Pearl,
                fontSize = 14.sp,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                playlist.subtitle,
                color = T.Slate,
                fontSize = 11.5.sp,
                maxLines = 2,
                lineHeight = 15.sp,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun SmartPlaylistDetailView(
    playlist: SmartPlaylistUi?,
    state: ScreenState,
    actions: ScreenActions,
    onBack: () -> Unit,
    onOpenPlayer: () -> Unit
) {
    if (playlist == null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            Text("Đang tải danh sách thông minh...", color = T.Slate, fontSize = 13.sp)
        }
        return
    }
    val accent = Color(playlist.accentHex)
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                GlassSurface(
                    Modifier.size(38.dp).liquidClickable(onClick = onBack),
                    active = true,
                    cornerRadius = 999.dp
                ) {
                    Icon(Icons.Rounded.ArrowBack, "Quay lại", Modifier.align(Alignment.Center).size(18.dp), tint = T.Pearl)
                }
                Text(
                    "DANH SÁCH THÔNG MINH",
                    color = accent,
                    fontSize = 10.5.sp,
                    fontWeight = FontWeight.Bold,
                    letterSpacing = 1.4.sp
                )
                GlassSurface(
                    Modifier.size(38.dp).liquidClickable(onClick = actions::refreshSmartPlaylists),
                    active = state.smartRefreshing,
                    cornerRadius = 999.dp
                ) {
                    Icon(Icons.Rounded.Refresh, "Tạo lại", Modifier.align(Alignment.Center).size(18.dp), tint = T.Pearl)
                }
            }
        }

        item {
            GlassSurface(Modifier.fillMaxWidth(), tint = accent, cornerRadius = 24.dp) {
                Column(
                    Modifier.fillMaxWidth().padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(14.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Artwork(playlist.tracks.firstOrNull()?.coverUrl.orEmpty(), Modifier.size(86.dp), corner = 18.dp)
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(
                                "${playlist.badge} · ${playlist.tracks.size} bài hát",
                                color = T.Mint,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold
                            )
                            Text(
                                playlist.title,
                                color = T.Pearl,
                                fontSize = 19.sp,
                                fontWeight = FontWeight.Bold,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                            )
                            Text(
                                playlist.subtitle,
                                color = T.Slate,
                                fontSize = 12.sp,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }

                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Box(
                            Modifier
                                .weight(1f)
                                .height(42.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .background(T.Coral)
                                .liquidClickable {
                                    playlist.tracks.firstOrNull()?.let { first ->
                                        actions.playTrack(first, playlist.tracks)
                                        onOpenPlayer()
                                    }
                                },
                            contentAlignment = Alignment.Center
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                Icon(Icons.Rounded.PlayArrow, null, Modifier.size(20.dp), tint = T.Pearl)
                                Text("Phát tất cả", color = T.Pearl, fontSize = 13.5.sp, fontWeight = FontWeight.Bold)
                            }
                        }
                        GlassSurface(
                            Modifier
                                .weight(1f)
                                .height(42.dp)
                                .liquidClickable {
                                    val shuffled = playlist.tracks.shuffled()
                                    shuffled.firstOrNull()?.let { first ->
                                        actions.playTrack(first, shuffled)
                                        onOpenPlayer()
                                    }
                                },
                            active = true,
                            cornerRadius = 999.dp
                        ) {
                            Row(
                                Modifier.align(Alignment.Center),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                Icon(Icons.Rounded.Shuffle, null, Modifier.size(18.dp), tint = T.Pearl)
                                Text("Trộn bài", color = T.Pearl, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold)
                            }
                        }
                    }
                }
            }
        }

        itemsIndexed(playlist.tracks, key = { _, t -> "sp-${playlist.id}-${t.videoId}" }) { idx, track ->
            val rank = (idx + 1).toString().padStart(2, '0')
            TrackRow(
                track = track,
                rankPrefix = rank,
                active = track.videoId == state.current?.videoId,
                playing = state.playing && track.videoId == state.current?.videoId,
                liked = state.vault.favorites.any { it.videoId == track.videoId },
                downloading = track.videoId in state.downloadingIds,
                onPlay = {
                    actions.playTrack(track, playlist.tracks)
                },
                onDownload = { actions.downloadOffline(track) },
                onDelete = { actions.deleteOffline(track) },
                onLike = { actions.toggleFavorite(track) }
            )
        }
    }
}

@Composable
private fun NowPlayingView(
    state: ScreenState,
    actions: ScreenActions,
    onClose: () -> Unit,
    openLyrics: () -> Unit
) {
    val track = state.current
    val effDur = if (state.durationSec > 0.0) state.durationSec else (track?.durationSec?.toDouble() ?: 0.0)
    val progress = if (effDur > 0.0) (state.positionSec / effDur).toFloat().coerceIn(0f, 1f) else 0f
    val liked = track != null && state.vault.favorites.any { it.videoId == track.videoId }
    val downloading = track != null && track.videoId in state.downloadingIds

    // Classic Apple Music Play/Pause spring artwork scale (120Hz smooth)
    val artScale by animateFloatAsState(
        targetValue = if (state.playing) 1f else 0.89f,
        animationSpec = spring(dampingRatio = 0.72f, stiffness = 340f),
        label = "artPlayScale"
    )

    Column(
        Modifier.fillMaxSize()
            .pointerInput(Unit) {
                var totalDy = 0f
                detectVerticalDragGestures(
                    onDragStart = { totalDy = 0f },
                    onDragEnd = { if (totalDy > 110f) onClose() },
                    onVerticalDrag = { _, dragAmount -> totalDy += dragAmount }
                )
            }
            .padding(horizontal = 24.dp, vertical = 14.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        // Top Bar (Figma v3.0 9:184)
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            GlassSurface(Modifier.size(38.dp).liquidClickable(onClick = onClose), cornerRadius = 999.dp) {
                Icon(Icons.Rounded.KeyboardArrowDown, "Thu gọn", Modifier.align(Alignment.Center).size(20.dp), tint = T.Pearl)
            }
            GlassSurface(cornerRadius = 999.dp) {
                Text(
                    if (track?.isCachedOffline == true) "AAC 256k · OFFLINE 0ms" else "AAC 256k · STREAMING",
                    Modifier.padding(horizontal = 12.dp, vertical = 5.dp),
                    color = T.Mint,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = 0.8.sp
                )
            }
            if (track != null) {
                GlassOfflineBtn(
                    cached = track.isCachedOffline,
                    downloading = downloading,
                    onDownload = { actions.downloadOffline(track) },
                    onDelete = { actions.deleteOffline(track) }
                )
            } else {
                Spacer(Modifier.size(36.dp))
            }
        }

        if (track == null) {
            Text("Chọn một bài hát để nghe trọn bài", color = T.Slate, fontSize = 14.sp)
            Spacer(Modifier.height(24.dp))
        } else {
            // Giant Floating Apple Music Artwork with Play/Pause spring scale + swipe left/right to skip
            Artwork(
                url = track.coverUrl,
                modifier = Modifier
                    .fillMaxWidth(0.90f)
                    .aspectRatio(1f)
                    .pointerInput(track.videoId) {
                        var totalDx = 0f
                        detectHorizontalDragGestures(
                            onDragStart = { totalDx = 0f },
                            onDragEnd = {
                                if (totalDx < -90f) actions.skipNext()
                                else if (totalDx > 90f) actions.skipPrev()
                            },
                            onHorizontalDrag = { _, dx -> totalDx += dx }
                        )
                    }
                    .graphicsLayer {
                        scaleX = artScale
                        scaleY = artScale
                    }
                    .shadow(if (state.playing) 28.dp else 14.dp, RoundedCornerShape(28.dp)),
                corner = 28.dp
            )

            // Song Meta + Heart Liquid Orb
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(Modifier.weight(1f).padding(end = 12.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(track.title, color = T.Pearl, fontSize = 23.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                        Text(track.artist, color = T.Slate, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                        if (track.isVerified) {
                            Icon(Icons.Rounded.Verified, "Nghệ sĩ tích xanh", Modifier.size(16.dp), tint = Color(0xFF38BDF8))
                        }
                    }
                }
                GlassSurface(
                    Modifier.size(40.dp).liquidClickable { actions.toggleFavorite(track) },
                    active = liked,
                    cornerRadius = 999.dp
                ) {
                    Icon(
                        if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                        "Yêu thích",
                        Modifier.align(Alignment.Center).size(18.dp),
                        tint = if (liked) T.Coral else T.Pearl
                    )
                }
            }

            // Luminous Coral-White Progress Scrubber
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    Modifier.fillMaxWidth().height(20.dp).pointerInput(effDur) {
                        detectTapGestures { offset ->
                            if (effDur > 0.0 && size.width > 0) {
                                actions.seekTo((offset.x / size.width).coerceIn(0f, 1f) * effDur)
                            }
                        }
                    },
                    contentAlignment = Alignment.CenterStart
                ) {
                    Box(Modifier.fillMaxWidth().height(5.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.16f)))
                    Box(
                        Modifier.fillMaxWidth(progress).height(5.dp).clip(CircleShape).background(
                            Brush.horizontalGradient(listOf(T.Pearl, T.Coral))
                        )
                    )
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(formatDuration(state.positionSec), color = T.Muted, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                    Text("Music/AuraWave", color = T.Slate, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                    Text("-${formatDuration((effDur - state.positionSec).coerceAtLeast(0.0))}", color = T.Muted, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                }
            }

            // Transport with 66dp Luminous Liquid Glass Play Orb + Interactive Shuffle & Repeat
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                IconButton(onClick = actions::toggleShuffle) {
                    Icon(
                        Icons.Rounded.Shuffle,
                        "Phát trộn bài",
                        Modifier.size(21.dp),
                        tint = if (state.shuffle) T.Mint else T.Slate
                    )
                }
                IconButton(onClick = actions::skipPrev) {
                    Icon(Icons.Rounded.SkipPrevious, "Bài trước", Modifier.size(30.dp), tint = T.Pearl)
                }
                GlassSurface(
                    Modifier.size(66.dp).liquidClickable(pressedScale = 0.92f, onClick = actions::togglePlay),
                    active = true,
                    cornerRadius = 999.dp
                ) {
                    Icon(
                        if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                        "Phát / Tạm dừng",
                        Modifier.align(Alignment.Center).size(30.dp),
                        tint = T.Pearl
                    )
                }
                IconButton(onClick = actions::skipNext) {
                    Icon(Icons.Rounded.SkipNext, "Bài tiếp", Modifier.size(30.dp), tint = T.Pearl)
                }
                IconButton(onClick = actions::cycleRepeat) {
                    Icon(
                        if (state.repeatMode == 2) Icons.Rounded.RepeatOne else Icons.Rounded.Repeat,
                        "Chế độ lặp lại",
                        Modifier.size(21.dp),
                        tint = if (state.repeatMode > 0) T.Mint else T.Muted
                    )
                }
            }

            // Bottom Floating Liquid Glass Action Capsule (Lyrics + Queue)
            val activeLine = state.lyrics.lastOrNull { it.timeSec <= state.positionSec }?.text
                ?: "Chạm để mở lời Karaoke đồng bộ..."
            LiquidDockSurface(
                Modifier.fillMaxWidth().liquidClickable(onClick = openLyrics),
                cornerRadius = 22.dp
            ) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 13.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("♪  $activeLine", Modifier.weight(1f).padding(end = 10.dp), color = T.Pearl, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text("Lời nhạc", color = T.Slate, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

@Composable
private fun KaraokeView(state: ScreenState, actions: ScreenActions, onClose: () -> Unit) {
    val listState = rememberLazyListState()

    // 60/120Hz frame-interpolated playback clock so lyrics glide smoothly on the exact beat
    var smoothPosSec by remember(state.current?.videoId) { mutableStateOf(state.positionSec) }
    val latestPos by rememberUpdatedState(state.positionSec)
    val latestPlaying by rememberUpdatedState(state.playing)

    LaunchedEffect(state.current?.videoId, state.positionSec, state.playing) {
        smoothPosSec = state.positionSec
        if (!state.playing) return@LaunchedEffect
        val anchorPos = state.positionSec
        val anchorNanos = System.nanoTime()
        while (latestPlaying) {
            withFrameNanos { frameNanos ->
                val elapsedSec = (frameNanos - anchorNanos).coerceAtLeast(0L) / 1_000_000_000.0
                val predicted = anchorPos + elapsedSec
                // Stay tightly locked to ExoPlayer while gliding smoothly between 100ms ticks
                smoothPosSec = if (kotlin.math.abs(predicted - latestPos) > 0.45) latestPos else predicted
            }
        }
    }

    // Gentle +0.14s melodic lead-in (Apple Music style) so line blooms right as vocals enter
    val displayPosSec = smoothPosSec + 0.14
    val activeIndex = remember(state.lyrics, displayPosSec) {
        state.lyrics.indexOfLast { it.timeSec <= displayPosSec }
    }

    LaunchedEffect(activeIndex, state.current?.videoId) {
        if (activeIndex >= 0) {
            listState.animateScrollToItem(index = activeIndex, scrollOffset = -210)
        }
    }

    Column(
        Modifier.fillMaxSize()
            .pointerInput(Unit) {
                var totalDy = 0f
                detectVerticalDragGestures(
                    onDragStart = { totalDy = 0f },
                    onDragEnd = { if (totalDy > 120f) onClose() },
                    onVerticalDrag = { _, dy -> totalDy += dy }
                )
            }
            .padding(horizontal = 24.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        // Track Header + Ultra-faded Frosted "Thu nhỏ" pill (opacity 0.34, ZERO offset controls!)
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Row(
                Modifier.weight(1f).padding(end = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Artwork(state.current?.coverUrl.orEmpty(), Modifier.size(46.dp), corner = 12.dp)
                Column {
                    Text(state.current?.title ?: "Lời Karaoke", color = T.Pearl, fontSize = 15.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(state.current?.artist.orEmpty(), color = T.Slate, fontSize = 12.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Box(Modifier.alpha(0.34f)) {
                GlassChip("⌄ Thu nhỏ", true, onClose)
            }
        }

        if (state.lyrics.isEmpty()) {
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    Text(
                        if (state.lyricsLoading) "Đang tải lời Karaoke đồng bộ..." else "Chưa có lời đồng bộ cho bài hát này",
                        color = T.Slate,
                        fontSize = 15.sp
                    )
                    if (!state.lyricsLoading) {
                        GlassChip("Nhập file .lrc", true, actions::importLyrics)
                    }
                }
            }
        } else {
            LazyColumn(
                state = listState,
                modifier = Modifier.weight(1f).fillMaxWidth().padding(vertical = 8.dp),
                contentPadding = PaddingValues(top = 72.dp, bottom = 140.dp),
                verticalArrangement = Arrangement.spacedBy(22.dp)
            ) {
                itemsIndexed(state.lyrics) { index, line ->
                    val active = index == activeIndex
                    val passed = index < activeIndex
                    val dist = kotlin.math.abs(index - activeIndex)
                    val targetAlpha = when {
                        active -> 1f
                        !passed && dist == 1 -> 0.50f
                        passed && dist == 1 -> 0.30f
                        dist == 2 -> 0.24f
                        else -> 0.14f
                    }
                    val animAlpha by animateFloatAsState(targetAlpha, tween(260, easing = FastOutSlowInEasing), label = "lyrAlpha")
                    val animScale by animateFloatAsState(
                        if (active) 1.04f else 0.97f,
                        spring(dampingRatio = 0.78f, stiffness = 340f),
                        label = "lyrScale"
                    )

                    Text(
                        line.text,
                        color = T.Pearl,
                        fontSize = if (active) 26.sp else 21.sp,
                        fontWeight = if (active) FontWeight.Bold else FontWeight.SemiBold,
                        lineHeight = if (active) 34.sp else 28.sp,
                        modifier = Modifier
                            .fillMaxWidth()
                            .graphicsLayer {
                                alpha = animAlpha
                                scaleX = animScale
                                scaleY = animScale
                                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0f, 0.5f)
                            }
                            .clickable { actions.seekTo(line.timeSec) }
                    )
                }
            }
        }

        // Floating Liquid Glass Transport Capsule
        Box(Modifier.fillMaxWidth().padding(bottom = 8.dp), contentAlignment = Alignment.Center) {
            LiquidDockSurface(cornerRadius = 999.dp) {
                Row(
                    Modifier.padding(horizontal = 24.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(26.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    IconButton(onClick = actions::skipPrev) { Icon(Icons.Rounded.SkipPrevious, "Bài trước", tint = T.Pearl) }
                    IconButton(onClick = actions::togglePlay) {
                        Icon(if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, "Phát / Tạm dừng", Modifier.size(28.dp), tint = T.Pearl)
                    }
                    IconButton(onClick = actions::skipNext) { Icon(Icons.Rounded.SkipNext, "Bài tiếp", tint = T.Pearl) }
                }
            }
        }
    }
}

@Composable
private fun SearchView(state: ScreenState, actions: ScreenActions) {
    Column(
        Modifier.fillMaxSize().padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        Text("Tìm kiếm", color = T.Pearl, fontSize = 27.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.6).sp)

        // Luminous Liquid Glass Search Capsule
        GlassSurface(Modifier.fillMaxWidth(), active = true, cornerRadius = 999.dp) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Icon(Icons.Rounded.Search, null, Modifier.size(18.dp), tint = T.Pearl)
                Box(Modifier.weight(1f)) {
                    if (state.search.query.isEmpty()) {
                        Text("Gõ 1 chữ để tìm bài hát...", color = T.Muted, fontSize = 14.sp)
                    }
                    BasicTextField(
                        value = state.search.query,
                        onValueChange = actions::search,
                        singleLine = true,
                        textStyle = TextStyle(color = T.Pearl, fontSize = 14.5.sp, fontWeight = FontWeight.SemiBold),
                        cursorBrush = SolidColor(T.Coral),
                        modifier = Modifier.fillMaxWidth()
                    )
                }
                if (state.search.query.isNotEmpty()) {
                    Icon(Icons.Rounded.Close, "Xóa", Modifier.size(16.dp).clickable { actions.search("") }, tint = T.Slate)
                } else {
                    Text("Chỉ bản gốc", color = T.Mint, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }

        if (state.search.query.isBlank()) {
            val autoKeywords = remember(state.trendingVn, state.vault.favorites, state.vault.recent) {
                val artists = (state.vault.favorites + state.vault.recent + state.trendingVn)
                    .mapNotNull { it.artist.split(',').firstOrNull()?.trim() }
                    .filter { it.length >= 2 && !it.equals("YouTube Music", true) }
                    .distinct()
                    .take(6)
                artists.ifEmpty { listOf("Sơn Tùng M-TP", "Đen Vâu", "HIEUTHUHAI", "Vũ.", "Wren Evans") }
            }
            val suggestedSongs = remember(state.smartPlaylists, state.trendingVn) {
                (state.smartPlaylists.firstOrNull()?.tracks.orEmpty() + state.trendingVn)
                    .distinctBy { it.videoId }
                    .take(6)
            }
            LazyColumn(
                Modifier.weight(1f).fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                item {
                    Text("Đề xuất tìm kiếm nhanh", color = T.Pearl, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                }
                item {
                    Row(
                        Modifier.horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        autoKeywords.forEach { kw ->
                            GlassChip(kw, false) { actions.search(kw) }
                        }
                    }
                }
                item {
                    Text("Khám phá theo tâm trạng", color = T.Pearl, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                }
                item {
                    val moods = listOf(
                        "Thịnh hành VN" to Color(0xFFFF375F),
                        "Indie Đêm Khuya" to Color(0xFF6366F1),
                        "V-Pop Tuyển Chọn" to Color(0xFFF97316),
                        "Acoustic Việt" to Color(0xFF14B8A6)
                    )
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        moods.chunked(2).forEach { pair ->
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                pair.forEach { (mood, tint) ->
                                    GlassSurface(
                                        Modifier.weight(1f).height(58.dp).liquidClickable { actions.search(mood) },
                                        tint = tint,
                                        cornerRadius = 18.dp
                                    ) {
                                        Text(mood, Modifier.align(Alignment.CenterStart).padding(horizontal = 14.dp), color = T.Pearl, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold)
                                    }
                                }
                            }
                        }
                    }
                }
                if (suggestedSongs.isNotEmpty()) {
                    item {
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text("Bài hát đề xuất cho bạn", color = T.Pearl, fontSize = 15.sp, fontWeight = FontWeight.Bold)
                            Text("Lọc sạch nhạc AI", color = T.Mint, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                        }
                    }
                    items(suggestedSongs, key = { "sug-${it.videoId}" }) { track ->
                        TrackRow(
                            track = track,
                            rankPrefix = null,
                            active = track.videoId == state.current?.videoId,
                            playing = state.playing && track.videoId == state.current?.videoId,
                            liked = state.vault.favorites.any { it.videoId == track.videoId },
                            downloading = track.videoId in state.downloadingIds,
                            onPlay = { actions.playTrack(track, suggestedSongs) },
                            onDownload = { actions.downloadOffline(track) },
                            onDelete = { actions.deleteOffline(track) },
                            onLike = { actions.toggleFavorite(track) }
                        )
                    }
                }
            }
        } else {
            GlassSurface(Modifier.fillMaxWidth().weight(1f), cornerRadius = 24.dp) {
                LazyColumn(
                    Modifier.fillMaxSize().padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    item {
                        Row(
                            Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text("Tự động đề xuất · Chỉ bản gốc", color = T.Muted, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                            Text("Đã chặn AI & Bìa AI", color = T.Mint, fontSize = 10.5.sp, fontWeight = FontWeight.SemiBold)
                        }
                    }
                    if (state.search.keywords.isNotEmpty()) {
                        item {
                            Row(
                                Modifier.horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                state.search.keywords.take(6).forEach { kw ->
                                    GlassChip(kw, false) { actions.search(kw) }
                                }
                            }
                        }
                    }
                    if (state.search.tracks.isEmpty()) {
                        item {
                            Text(
                                "Đang tìm & đề xuất bài hát bản gốc cho \"${state.search.query}\"...",
                                color = T.Slate,
                                fontSize = 12.5.sp,
                                modifier = Modifier.padding(vertical = 8.dp)
                            )
                        }
                    } else {
                        items(state.search.tracks, key = { "sr-${it.videoId}" }) { track ->
                            TrackRow(
                                track = track,
                                rankPrefix = null,
                                active = track.videoId == state.current?.videoId,
                                playing = state.playing && track.videoId == state.current?.videoId,
                                liked = state.vault.favorites.any { it.videoId == track.videoId },
                                downloading = track.videoId in state.downloadingIds,
                                onPlay = { actions.playTrack(track, state.search.tracks) },
                                onDownload = { actions.downloadOffline(track) },
                                onDelete = { actions.deleteOffline(track) },
                                onLike = { actions.toggleFavorite(track) }
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun LibraryView(
    state: ScreenState,
    actions: ScreenActions,
    selectedTab: Int,
    onSelectTab: (Int) -> Unit,
    onJumpHome: () -> Unit
) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        item {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text("Thư viện", color = T.Pearl, fontSize = 27.sp, fontWeight = FontWeight.Bold, letterSpacing = (-0.6).sp)
                GlassSurface(tint = T.Mint, active = true, cornerRadius = 999.dp) {
                    Row(
                        Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp)
                    ) {
                        Icon(Icons.Rounded.Shield, null, Modifier.size(13.dp), tint = T.Mint)
                        Text("AES-256 Vault", color = T.Mint, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        }

        item {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("Bộ sưu tập", "Offline (${state.vault.offline.size})", "Yêu thích (${state.vault.favorites.size})").forEachIndexed { idx, label ->
                    GlassChip(label, selectedTab == idx) { onSelectTab(idx) }
                }
                GlassChip("+ Thêm file", false) { actions.importAudio() }
                GlassChip("Cập nhật (v${state.appVersion})", false) { actions.checkUpdate() }
            }
        }

        if (selectedTab == 0) {
            item {
                val bentoItems = listOf(
                    Triple("BXH Spotify VN", "${state.trendingVn.size} bài · Lượt nghe hàng ngày", Color(0xFF1DB954) to onJumpHome),
                    Triple("Đài Phát Hợp Gu", "Cá nhân hóa · ${state.taste.size} bài", Color(0xFFF97316) to onJumpHome),
                    Triple("Bài hát đã thích", "AES-256 · ${state.vault.favorites.size} bài", Color(0xFF8B5CF6) to { onSelectTab(2) }),
                    Triple("Đã tải Offline", "Music/AuraWave · ${state.vault.offline.size} bài", Color(0xFF14B8A6) to { onSelectTab(1) })
                )
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    bentoItems.chunked(2).forEach { pair ->
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            pair.forEach { (title, sub, meta) ->
                                GlassSurface(
                                    Modifier.weight(1f).height(86.dp).liquidClickable(onClick = meta.second),
                                    tint = meta.first,
                                    cornerRadius = 20.dp
                                ) {
                                    Column(Modifier.align(Alignment.BottomStart).padding(14.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Text(title, color = T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.Bold)
                                        Text(sub, color = T.Slate, fontSize = 11.sp)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        val listTracks = when (selectedTab) {
            1 -> state.vault.offline
            2 -> state.vault.favorites
            else -> state.vault.offline
        }
        item {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (selectedTab == 2) "Bài hát đã thích" else "Lưu trong Music/AuraWave",
                    color = T.Pearl,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Bold
                )
                Text("Chạm thùng rác để xóa", color = T.Coral, fontSize = 11.sp, fontWeight = FontWeight.Medium)
            }
        }
        if (listTracks.isEmpty()) {
            item { Text("Chưa có bài hát nào. Bấm nút tải xuống để lưu thẳng vào Music/AuraWave.", color = T.Muted, fontSize = 12.sp) }
        } else {
            items(listTracks, key = { "lib-${selectedTab}-${it.videoId}" }) { track ->
                TrackRow(
                    track = track,
                    rankPrefix = null,
                    active = track.videoId == state.current?.videoId,
                    playing = state.playing && track.videoId == state.current?.videoId,
                    liked = state.vault.favorites.any { it.videoId == track.videoId },
                    downloading = track.videoId in state.downloadingIds,
                    onPlay = { actions.playTrack(track, listTracks) },
                    onDownload = { actions.downloadOffline(track) },
                    onDelete = { actions.deleteOffline(track) },
                    onLike = { actions.toggleFavorite(track) }
                )
            }
        }
    }
}

@Composable
fun GlassChip(label: String, active: Boolean, onClick: () -> Unit) {
    GlassSurface(Modifier.liquidClickable(onClick = onClick), active = active, cornerRadius = 999.dp) {
        Text(
            label,
            Modifier.padding(horizontal = 15.dp, vertical = 8.dp),
            color = if (active) T.Pearl else T.Slate,
            fontSize = 12.sp,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium
        )
    }
}

@Composable
fun AlbumCard(track: Track, modifier: Modifier = Modifier, onClick: () -> Unit) {
    GlassSurface(modifier.liquidClickable(onClick = onClick), cornerRadius = 22.dp) {
        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
            Artwork(track.coverUrl, Modifier.fillMaxWidth().aspectRatio(1f), corner = 15.dp)
            Text(track.title, color = T.Pearl, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(track.artist, color = T.Slate, fontSize = 11.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (track.isVerified) {
                    Icon(Icons.Rounded.Verified, "Tích xanh", Modifier.size(13.dp), tint = Color(0xFF38BDF8))
                }
            }
        }
    }
}

@Composable
fun TrackRow(
    track: Track,
    rankPrefix: String?,
    active: Boolean,
    playing: Boolean,
    liked: Boolean,
    downloading: Boolean,
    onPlay: () -> Unit,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
    onLike: () -> Unit
) {
    Row(
        Modifier
            .fillMaxWidth()
            .height(62.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(if (active) Color.White.copy(alpha = 0.11f) else Color.White.copy(alpha = 0.038f))
            .border(1.dp, if (active) T.Specular else T.Border, RoundedCornerShape(16.dp))
            .liquidClickable(pressedScale = 0.98f, onClick = onPlay)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (rankPrefix != null) {
            Column(Modifier.width(28.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                if (active) {
                    LiveEqualizerBars(playing)
                } else {
                    Text(rankPrefix, color = T.Muted, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
                    track.rankChange?.takeIf { it.isNotBlank() }?.let { rc ->
                        val (label, col) = when {
                            rc == "NEW" -> "NEW" to T.Mint
                            rc == "RE" -> "RE" to Color(0xFF38BDF8)
                            rc.startsWith("+") -> "▲${rc.drop(1)}" to Color(0xFF1ED760)
                            rc.startsWith("-") -> "▼${rc.drop(1)}" to T.Coral
                            else -> "–" to T.Muted
                        }
                        Text(label, color = col, fontSize = 9.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace)
                    }
                }
            }
        }
        Artwork(track.coverUrl, Modifier.size(46.dp), corner = 12.dp)
        Column(Modifier.weight(1f).padding(horizontal = 11.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(track.title, color = if (active) T.Coral else T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val streamTag = track.dailyStreams?.let { "${formatSpotifyStreams(it)} lượt/ngày" }
            val sub = buildString {
                append(track.artist)
                if (streamTag != null) append(" · ").append(streamTag)
                if (track.isCachedOffline) append(" · Offline 0ms")
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(sub, color = T.Slate, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (track.isVerified) {
                    Icon(Icons.Rounded.Verified, "Nghệ sĩ / Công ty chủ quản tích xanh", Modifier.size(13.dp), tint = Color(0xFF38BDF8))
                }
            }
        }
        IconButton(onClick = onLike, modifier = Modifier.size(34.dp)) {
            Icon(
                if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                "Yêu thích",
                Modifier.size(16.dp),
                tint = if (liked) T.Coral else T.Slate
            )
        }
        Spacer(Modifier.width(4.dp))
        GlassOfflineBtn(track.isCachedOffline, downloading, onDownload, onDelete)
    }
}

@Composable
private fun Artwork(url: String, modifier: Modifier, corner: Dp = 14.dp) {
    val shape = RoundedCornerShape(corner)
    Box(
        modifier
            .clip(shape)
            .background(Brush.linearGradient(listOf(Color(0xFFFB923C), Color(0xFFE11D48), Color(0xFF4C1D95))))
            .border(1.dp, T.Specular, shape)
    ) {
        if (url.isNotBlank()) {
            AsyncImage(
                model = url,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize()
            )
        } else {
            Icon(Icons.Rounded.MusicNote, null, Modifier.align(Alignment.Center).size(22.dp), tint = T.Pearl.copy(alpha = 0.85f))
        }
    }
}

@Composable
fun GlassOfflineBtn(cached: Boolean, downloading: Boolean, onDownload: () -> Unit, onDelete: () -> Unit) {
    GlassSurface(
        Modifier.size(34.dp).liquidClickable(enabled = !downloading) {
            if (cached) onDelete() else onDownload()
        },
        tint = if (cached) T.Mint else null,
        cornerRadius = 999.dp
    ) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            when {
                downloading -> CircularProgressIndicator(Modifier.size(14.dp), color = T.Mint, strokeWidth = 1.8.dp)
                cached -> Icon(Icons.Rounded.DeleteOutline, "Xóa bài hát đã tải", Modifier.size(16.dp), tint = T.Mint)
                else -> Icon(Icons.Rounded.Download, "Tải về máy", Modifier.size(16.dp), tint = T.Pearl)
            }
        }
    }
}

@Composable
fun FloatingMiniPlayer(
    state: ScreenState,
    toggle: () -> Unit,
    onSkipNext: () -> Unit,
    onSkipPrev: () -> Unit,
    open: () -> Unit
) {
    val track = state.current ?: return
    LiquidDockSurface(
        Modifier.fillMaxWidth()
            .pointerInput(track.videoId) {
                var dxSum = 0f
                detectHorizontalDragGestures(
                    onDragStart = { dxSum = 0f },
                    onDragEnd = {
                        if (dxSum < -80f) onSkipNext()
                        else if (dxSum > 80f) onSkipPrev()
                    },
                    onHorizontalDrag = { _, dx -> dxSum += dx }
                )
            }
            .pointerInput(Unit) {
                var dySum = 0f
                detectVerticalDragGestures(
                    onDragStart = { dySum = 0f },
                    onDragEnd = { if (dySum < -55f) open() },
                    onVerticalDrag = { _, dy -> dySum += dy }
                )
            }
            .liquidClickable(pressedScale = 0.985f, onClick = open),
        cornerRadius = 22.dp
    ) {
        Column(Modifier.fillMaxWidth()) {
            Row(
                Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Artwork(track.coverUrl, Modifier.size(40.dp), corner = 11.dp)
                Column(Modifier.weight(1f).padding(horizontal = 11.dp)) {
                    Text(track.title, color = T.Pearl, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        if (track.isCachedOffline) "${track.artist} · Offline 0ms" else track.artist,
                        color = T.Slate,
                        fontSize = 11.5.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                GlassSurface(Modifier.size(34.dp).liquidClickable(onClick = toggle), active = true, cornerRadius = 999.dp) {
                    Icon(
                        if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                        "Phát / Tạm dừng",
                        Modifier.align(Alignment.Center).size(18.dp),
                        tint = T.Pearl
                    )
                }
            }
            val effDur = if (state.durationSec > 0.0) state.durationSec else track.durationSec.toDouble()
            val progress = if (effDur > 0.0) (state.positionSec / effDur).toFloat().coerceIn(0f, 1f) else 0f
            Box(Modifier.fillMaxWidth().height(2.5.dp).background(Color.White.copy(alpha = 0.14f))) {
                Box(
                    Modifier.fillMaxWidth(progress).fillMaxHeight().background(
                        Brush.horizontalGradient(listOf(T.Pearl, T.Coral))
                    )
                )
            }
        }
    }
}

@Composable
fun FloatingTabDock(selected: String, onSelect: (String) -> Unit) {
    val items = listOf(
        Triple("HOME", "Khám phá", Icons.Rounded.Home),
        Triple("PLAYER", "Đang phát", Icons.Rounded.GraphicEq),
        Triple("SEARCH", "Tìm kiếm", Icons.Rounded.Search),
        Triple("LIBRARY", "Thư viện", Icons.Rounded.LibraryMusic)
    )
    LiquidDockSurface(Modifier.fillMaxWidth(), cornerRadius = 999.dp) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 7.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            items.forEach { (key, label, icon) ->
                val active = selected == key
                val iconTint by animateColorAsState(if (active) T.Coral else T.Muted, tween(200), label = "tabTint")
                val textTint by animateColorAsState(if (active) T.Pearl else T.Muted, tween(200), label = "tabText")
                Box(
                    Modifier
                        .weight(1f)
                        .clip(RoundedCornerShape(999.dp))
                        .then(
                            if (active) Modifier
                                .background(Brush.linearGradient(listOf(Color.White.copy(0.24f), Color.White.copy(0.10f))))
                                .border(1.dp, T.Specular, RoundedCornerShape(999.dp))
                            else Modifier
                        )
                        .liquidClickable(pressedScale = 0.94f) { onSelect(key) }
                        .padding(vertical = 6.dp),
                    contentAlignment = Alignment.Center
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Icon(icon, label, Modifier.size(19.dp), tint = iconTint)
                        Text(label, color = textTint, fontSize = 10.sp, fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium)
                    }
                }
            }
        }
    }
}

@Composable
private fun UpdatePromptOverlay(
    prompt: UpdatePromptState,
    onInstall: () -> Unit,
    onDismiss: () -> Unit
) {
    Box(
        Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.56f)).clickable(enabled = !prompt.downloading, onClick = onDismiss),
        contentAlignment = Alignment.Center
    ) {
        LiquidDockSurface(
            Modifier.fillMaxWidth().padding(horizontal = 24.dp).clickable(enabled = false) {},
            cornerRadius = 26.dp
        ) {
            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(Icons.Rounded.SystemUpdate, null, Modifier.size(20.dp), tint = T.Mint)
                    Text("Có bản cập nhật mới v${prompt.latestVersion}", color = T.Pearl, fontSize = 17.sp, fontWeight = FontWeight.Bold)
                }
                Text(prompt.notes, color = T.Slate, fontSize = 13.sp, lineHeight = 19.sp)
                if (prompt.downloading) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        LinearProgressIndicator(
                            progress = { prompt.progressPct / 100f },
                            modifier = Modifier.fillMaxWidth().height(5.dp).clip(CircleShape),
                            color = T.Mint,
                            trackColor = Color.White.copy(alpha = 0.14f)
                        )
                        Text("Đang tải bản cập nhật... ${prompt.progressPct}%", color = T.Mint, fontSize = 11.5.sp, fontWeight = FontWeight.Medium)
                    }
                } else {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        GlassSurface(Modifier.weight(1f).liquidClickable(onClick = onDismiss), cornerRadius = 999.dp) {
                            Text("Để sau", Modifier.align(Alignment.Center).padding(vertical = 11.dp), color = T.Slate, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                        }
                        GlassSurface(Modifier.weight(1f).liquidClickable(onClick = onInstall), active = true, tint = T.Coral, cornerRadius = 999.dp) {
                            Text("Cập nhật ngay", Modifier.align(Alignment.Center).padding(vertical = 11.dp), color = T.Pearl, fontSize = 13.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun LaunchIntro() {
    var visible by remember { mutableStateOf(true) }
    val opacity = remember { Animatable(1f) }
    val pulse = remember { Animatable(0f) }
    val motionEnabled = remember { ValueAnimator.areAnimatorsEnabled() }
    if (visible) {
        LaunchedEffect(Unit) {
            if (motionEnabled) pulse.animateTo(1f, tween(980, easing = FastOutSlowInEasing)) else delay(180)
            opacity.animateTo(0f, tween(if (motionEnabled) 460 else 150, easing = FastOutSlowInEasing))
            visible = false
        }
        Box(
            Modifier.fillMaxSize().graphicsLayer {
                alpha = opacity.value
                val scale = 1f + (1f - opacity.value) * 0.04f
                scaleX = scale
                scaleY = scale
            }.background(T.BgDeep)
                .clickable(enabled = opacity.value >= 0.95f) { visible = false }
                .semantics { contentDescription = "Bỏ qua mở đầu" },
            contentAlignment = Alignment.Center
        ) {
            Box(Modifier.size(260.dp).blur(30.dp).background(Brush.radialGradient(listOf(T.Coral.copy(alpha = 0.16f), T.BgDeep))))
            Canvas(Modifier.size(190.dp)) {
                if (motionEnabled) {
                    repeat(2) { index ->
                        val phase = ((pulse.value * 1.8f + index * 0.5f) % 1f)
                        drawCircle(
                            (if (index == 0) T.Mint else T.Coral).copy(alpha = 0.28f * (1f - phase)),
                            radius = 38.dp.toPx() + phase * 52.dp.toPx(),
                            style = Stroke(1.2.dp.toPx())
                        )
                    }
                }
            }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                GlassSurface(Modifier.size(78.dp), active = true, cornerRadius = 39.dp) {
                    Row(
                        Modifier.align(Alignment.Center),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        listOf(12, 20, 28, 20, 12).forEachIndexed { index, h ->
                            val factor = if (motionEnabled) 0.78f + 0.22f *
                                kotlin.math.sin(pulse.value * 12f + index * 0.8f).let { kotlin.math.abs(it) } else 1f
                            Box(
                                Modifier.width(2.4.dp).height((h * factor).dp)
                                    .background(if (index == 2) T.Mint else T.Pearl.copy(alpha = 0.9f), CircleShape)
                            )
                        }
                    }
                }
                Spacer(Modifier.height(18.dp))
                Text("AURAWAVE", color = T.Pearl, fontSize = 17.sp, letterSpacing = 4.5.sp, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}
