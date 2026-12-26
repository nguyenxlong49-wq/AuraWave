package dev.aurawave.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import dev.aurawave.designsystem.AuraWaveTheme
import dev.aurawave.designsystem.GlassSurface
import dev.aurawave.designsystem.MinimalGlassTokens as T
import kotlinx.coroutines.delay

data class Track(
    val videoId: String,
    val title: String,
    val artist: String,
    val album: String,
    val durationSec: Int,
    val coverUrl: String,
    val isCachedOffline: Boolean
)
data class LyricLine(val timeSec: Double, val text: String)
data class TasteSection(val title: String, val tracks: List<Track>)
data class VaultSummary(val favorites: List<Track>, val offline: List<Track>, val recent: List<Track>)
data class SearchSuggestionState(val query: String = "", val tracks: List<Track> = emptyList(), val keywords: List<String> = emptyList())
data class ScreenState(
    val current: Track? = null,
    val playing: Boolean = false,
    val positionSec: Double = 0.0,
    val durationSec: Double = 0.0,
    val home: List<TasteSection> = emptyList(),
    val lyrics: List<LyricLine> = emptyList(),
    val search: SearchSuggestionState = SearchSuggestionState(),
    val vault: VaultSummary = VaultSummary(emptyList(), emptyList(), emptyList()),
    val trendingVn: List<Track> = emptyList(),
    val taste: List<Track> = emptyList(),
    val downloadingIds: Set<String> = emptySet()
)

interface ScreenActions {
    fun playTrack(track: Track, queue: List<Track>)
    fun togglePlay()
    fun seekTo(sec: Double)
    fun skipNext()
    fun skipPrev()
    fun search(query: String)
    fun downloadOffline(track: Track)
    fun deleteOffline(track: Track) {}
    fun toggleFavorite(track: Track)
    fun importAudio() {}
    fun importLyrics() {}
}

private enum class Page { HOME, PLAYER, LYRICS, SEARCH, LIBRARY }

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

    val ambientTop = when (page) {
        Page.HOME -> Color(0xFF142222)
        Page.PLAYER -> Color(0xFF2A211C)
        Page.LYRICS -> Color(0xFF241E20)
        Page.SEARCH -> Color(0xFF141922)
        Page.LIBRARY -> Color(0xFF141E20)
    }

    AuraWaveTheme {
        Box(
            Modifier.fillMaxSize().background(
                Brush.verticalGradient(
                    0f to ambientTop,
                    0.42f to T.BgDeep,
                    1f to T.BgDeep
                )
            )
        ) {
            Column(Modifier.fillMaxSize().systemBarsPadding()) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    when (page) {
                        Page.HOME -> HomeView(
                            state = state,
                            actions = actions,
                            selectedFilter = homeFilter,
                            onSelectFilter = { homeFilter = it },
                            onOpenSearch = { lastTab = Page.SEARCH; page = Page.SEARCH }
                        )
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

                if (page != Page.PLAYER && page != Page.LYRICS) {
                    Column(
                        Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        if (state.current != null) {
                            FloatingMiniPlayer(state, actions::togglePlay) {
                                lastTab = page
                                page = Page.PLAYER
                            }
                        }
                        FloatingTabDock(
                            selected = page.name,
                            onSelect = {
                                val next = Page.valueOf(it)
                                lastTab = next
                                page = next
                            }
                        )
                    }
                }
            }
            LaunchIntro()
        }
    }
}

@Composable
private fun HomeView(
    state: ScreenState,
    actions: ScreenActions,
    selectedFilter: Int,
    onSelectFilter: (Int) -> Unit,
    onOpenSearch: () -> Unit
) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 22.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        // Brand Header (Figma 9:124)
        item {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text("AURAWAVE", color = T.Muted, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 1.6.sp)
                    Text("Buổi sáng êm dịu", color = T.Pearl, fontSize = 23.sp, fontWeight = FontWeight.Medium, letterSpacing = (-0.5).sp)
                }
                Box(
                    Modifier.size(38.dp).clip(CircleShape).background(T.Whisper)
                        .border(1.dp, T.Border, CircleShape).clickable(onClick = onOpenSearch),
                    contentAlignment = Alignment.Center
                ) {
                    Icon(Icons.Rounded.Search, "Tìm kiếm", Modifier.size(18.dp), tint = T.Pearl)
                }
            }
        }

        // Subtle Frosted Filter Chips
        item {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("Tất cả", "Thịnh hành", "V-Pop", "Indie").forEachIndexed { idx, label ->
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

        // Frosted Glass "Hợp gu của bạn" Panel with 2-column TasteCards (Figma 9:124)
        item {
            GlassSurface(Modifier.fillMaxWidth(), cornerRadius = 20.dp) {
                Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Icon(Icons.Rounded.AutoAwesome, null, Modifier.size(15.dp), tint = T.Mint)
                            Text("Hợp gu của bạn", color = T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                        }
                        Text("Đài phát cá nhân", color = T.Slate, fontSize = 11.sp)
                    }
                    if (state.taste.isEmpty()) {
                        Text("Đang tải gợi ý hợp gu...", color = T.Slate, fontSize = 12.sp)
                    } else {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            state.taste.take(2).forEach { track ->
                                TasteCard(
                                    track = track,
                                    reason = "Hợp gu của bạn",
                                    modifier = Modifier.weight(1f),
                                    onClick = { actions.playTrack(track, state.taste) }
                                )
                            }
                        }
                    }
                }
            }
        }

        // Vietnam Top 20 Header
        item {
            Row(
                Modifier.fillMaxWidth().padding(top = 4.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text("Thịnh hành tại Việt Nam", color = T.Pearl, fontSize = 15.sp, fontWeight = FontWeight.Medium)
                Text("Top 20", color = T.Muted, fontSize = 11.sp)
            }
        }

        if (state.trendingVn.isEmpty()) {
            item { Text("Đang tải bảng xếp hạng YouTube Music...", color = T.Slate, fontSize = 13.sp) }
        } else {
            itemsIndexed(state.trendingVn.take(20), key = { _, t -> "chart-${t.videoId}" }) { idx, track ->
                val rank = (idx + 1).toString().padStart(2, '0')
                TrackRow(
                    track = track,
                    rankPrefix = rank,
                    active = track.videoId == state.current?.videoId,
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

    Column(
        Modifier.fillMaxSize().padding(horizontal = 26.dp, vertical = 14.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        // Minimal Top Bar (Figma 9:184)
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                Modifier.size(36.dp).clip(CircleShape).background(T.Whisper)
                    .border(1.dp, T.Border, CircleShape).clickable(onClick = onClose),
                contentAlignment = Alignment.Center
            ) {
                Icon(Icons.Rounded.KeyboardArrowDown, "Thu gọn", Modifier.size(20.dp), tint = T.Pearl)
            }
            Text("ĐÀI PHÁT HỢP GU", color = T.Slate, fontSize = 10.sp, fontWeight = FontWeight.Medium, letterSpacing = 1.4.sp)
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
            // Floating Hero Artwork
            Artwork(
                url = track.coverUrl,
                modifier = Modifier.fillMaxWidth(0.88f).aspectRatio(1f)
                    .shadow(24.dp, RoundedCornerShape(24.dp)),
                corner = 24.dp
            )

            // Song Meta + Heart Orb
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(Modifier.weight(1f).padding(end = 12.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(track.title, color = T.Pearl, fontSize = 22.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(track.artist, color = T.Slate, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Box(
                    Modifier.size(38.dp).clip(CircleShape).background(T.Whisper)
                        .border(1.dp, T.Border, CircleShape).clickable { actions.toggleFavorite(track) },
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                        "Yêu thích",
                        Modifier.size(18.dp),
                        tint = if (liked) T.Mint else T.Slate
                    )
                }
            }

            // Hairline 2.5dp Scrubber (Figma 9:184)
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    Modifier.fillMaxWidth().height(18.dp).pointerInput(effDur) {
                        detectTapGestures { offset ->
                            if (effDur > 0.0 && size.width > 0) {
                                actions.seekTo((offset.x / size.width).coerceIn(0f, 1f) * effDur)
                            }
                        }
                    },
                    contentAlignment = Alignment.CenterStart
                ) {
                    Box(Modifier.fillMaxWidth().height(2.5.dp).clip(CircleShape).background(T.Elevated))
                    Box(Modifier.fillMaxWidth(progress).height(2.5.dp).clip(CircleShape).background(T.Pearl))
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Text(formatDuration(state.positionSec), color = T.Muted, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                    Text(
                        if (track.isCachedOffline) "Offline · 0ms" else "Streaming · Full",
                        color = T.Mint,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Medium
                    )
                    Text(formatDuration(effDur), color = T.Muted, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
                }
            }

            // Minimal Transport + 64dp Frosted Play Orb
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Icon(Icons.Rounded.Shuffle, null, Modifier.size(20.dp), tint = T.Slate)
                IconButton(onClick = actions::skipPrev) {
                    Icon(Icons.Rounded.SkipPrevious, "Bài trước", Modifier.size(28.dp), tint = T.Pearl)
                }
                Box(
                    Modifier.size(64.dp).clip(CircleShape).background(T.Active)
                        .border(1.dp, T.Specular, CircleShape).clickable(onClick = actions::togglePlay),
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                        "Phát / Tạm dừng",
                        Modifier.size(28.dp),
                        tint = T.Pearl
                    )
                }
                IconButton(onClick = actions::skipNext) {
                    Icon(Icons.Rounded.SkipNext, "Bài tiếp", Modifier.size(28.dp), tint = T.Pearl)
                }
                Icon(Icons.Rounded.Repeat, null, Modifier.size(20.dp), tint = T.Muted)
            }

            // Subtle Frosted Glass Lyrics Peek Pill
            val activeLine = state.lyrics.lastOrNull { it.timeSec <= state.positionSec }?.text
                ?: "Chạm để xem lời Karaoke đồng bộ..."
            GlassSurface(Modifier.fillMaxWidth().clickable(onClick = openLyrics), cornerRadius = 18.dp) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 13.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("♪  $activeLine", Modifier.weight(1f).padding(end = 10.dp), color = T.Pearl, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text("Lời nhạc", color = T.Slate, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                }
            }
        }
    }
}

@Composable
private fun KaraokeView(state: ScreenState, actions: ScreenActions, onClose: () -> Unit) {
    val listState = rememberLazyListState()
    val activeIndex = state.lyrics.indexOfLast { it.timeSec <= state.positionSec }
    LaunchedEffect(activeIndex) {
        if (activeIndex >= 0) listState.animateScrollToItem(activeIndex.coerceAtLeast(0))
    }

    Column(
        Modifier.fillMaxSize().padding(horizontal = 24.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.SpaceBetween
    ) {
        // Track Header + Ultra-faded Frosted "Thu nhỏ" pill (opacity 0.34, ZERO offset buttons!)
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
                Artwork(state.current?.coverUrl.orEmpty(), Modifier.size(42.dp), corner = 10.dp)
                Column {
                    Text(state.current?.title ?: "Lời Karaoke", color = T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(state.current?.artist.orEmpty(), color = T.Slate, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Box(Modifier.alpha(0.34f)) {
                GlassChip("⌄ Thu nhỏ", false, onClose)
            }
        }

        // Airy Minimal Karaoke Stream
        if (state.lyrics.isEmpty()) {
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Text("Đang tìm lời đồng bộ cho bài hát...", color = T.Slate, fontSize = 15.sp)
            }
        } else {
            LazyColumn(
                state = listState,
                modifier = Modifier.weight(1f).fillMaxWidth().padding(vertical = 18.dp),
                verticalArrangement = Arrangement.spacedBy(20.dp)
            ) {
                itemsIndexed(state.lyrics) { index, line ->
                    val active = state.positionSec >= line.timeSec &&
                        (index == state.lyrics.lastIndex || state.positionSec < state.lyrics[index + 1].timeSec)
                    val dist = kotlin.math.abs(index - activeIndex)
                    val alpha = when {
                        active -> 1f
                        dist == 1 -> 0.36f
                        dist == 2 -> 0.24f
                        else -> 0.16f
                    }
                    Text(
                        line.text,
                        color = T.Pearl.copy(alpha = alpha),
                        fontSize = if (active) 24.sp else 19.sp,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                        lineHeight = if (active) 32.sp else 26.sp,
                        modifier = Modifier.clickable { actions.seekTo(line.timeSec) }
                    )
                }
            }
        }

        // Floating Minimal Dark-Glass Transport Pill (Figma 9:226)
        Box(Modifier.fillMaxWidth().padding(bottom = 8.dp), contentAlignment = Alignment.Center) {
            Row(
                Modifier.clip(RoundedCornerShape(999.dp)).background(T.Dock)
                    .border(1.dp, T.Border, RoundedCornerShape(999.dp))
                    .padding(horizontal = 24.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(24.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                IconButton(onClick = actions::skipPrev) { Icon(Icons.Rounded.SkipPrevious, "Bài trước", tint = T.Pearl) }
                IconButton(onClick = actions::togglePlay) {
                    Icon(if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, "Phát / Tạm dừng", tint = T.Pearl)
                }
                IconButton(onClick = actions::skipNext) { Icon(Icons.Rounded.SkipNext, "Bài tiếp", tint = T.Pearl) }
            }
        }
    }
}

@Composable
private fun SearchView(state: ScreenState, actions: ScreenActions) {
    Column(
        Modifier.fillMaxSize().padding(horizontal = 22.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        Text("Tìm kiếm", color = T.Pearl, fontSize = 23.sp, fontWeight = FontWeight.Medium)

        // Frosted Glass Capsule Omnibox (Figma 9:250 — NO Material rectangle border!)
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(999.dp))
                .background(T.Elevated).border(1.dp, T.Specular, RoundedCornerShape(999.dp))
                .padding(horizontal = 16.dp, vertical = 12.dp),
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
                    textStyle = TextStyle(color = T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.Medium),
                    cursorBrush = SolidColor(T.Mint),
                    modifier = Modifier.fillMaxWidth()
                )
            }
            if (state.search.query.isNotEmpty()) {
                Icon(
                    Icons.Rounded.Close,
                    "Xóa",
                    Modifier.size(16.dp).clickable { actions.search("") },
                    tint = T.Slate
                )
            } else {
                Text("Chỉ bản gốc", color = T.Mint, fontSize = 11.sp, fontWeight = FontWeight.Medium)
            }
        }

        if (state.search.query.isBlank()) {
            Text("Khám phá theo tâm trạng", color = T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            val moods = listOf("Thịnh hành VN", "Indie Đêm Khuya", "V-Pop Tuyển Chọn", "Acoustic & Lofi")
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                moods.chunked(2).forEach { pair ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        pair.forEach { mood ->
                            GlassSurface(Modifier.weight(1f).height(58.dp).clickable { actions.search(mood) }, cornerRadius = 16.dp) {
                                Text(mood, Modifier.align(Alignment.CenterStart).padding(horizontal = 14.dp), color = T.Pearl, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                            }
                        }
                    }
                }
            }
        } else {
            // Whisper Glass Instant Suggestions Sheet
            GlassSurface(Modifier.fillMaxWidth().weight(1f), cornerRadius = 20.dp) {
                LazyColumn(
                    Modifier.fillMaxSize().padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    item { Text("Gợi ý tức thì · Chỉ bản gốc", color = T.Muted, fontSize = 11.sp, fontWeight = FontWeight.Medium) }
                    items(state.search.keywords.take(3)) { kw ->
                        Row(
                            Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).clickable { actions.search(kw) }.padding(vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            Icon(Icons.Rounded.Search, null, Modifier.size(14.dp), tint = T.Muted)
                            Text(kw, color = T.Pearl.copy(alpha = 0.9f), fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                    items(state.search.tracks, key = { "sr-${it.videoId}" }) { track ->
                        TrackRow(
                            track = track,
                            rankPrefix = null,
                            active = track.videoId == state.current?.videoId,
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
        contentPadding = PaddingValues(horizontal = 22.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header + AES-256 Vault Badge (Figma 9:303)
        item {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text("Thư viện", color = T.Pearl, fontSize = 23.sp, fontWeight = FontWeight.Medium)
                Row(
                    Modifier.clip(RoundedCornerShape(999.dp)).background(T.Whisper)
                        .border(1.dp, T.Specular, RoundedCornerShape(999.dp))
                        .padding(horizontal = 11.dp, vertical = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    Icon(Icons.Rounded.Shield, null, Modifier.size(13.dp), tint = T.Mint)
                    Text("AES-256 Vault", color = T.Mint, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                }
            }
        }

        // Filter Chips + Import Music/LRC
        item {
            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                listOf("Bộ sưu tập", "Offline (${state.vault.offline.size})", "Yêu thích (${state.vault.favorites.size})").forEachIndexed { idx, label ->
                    GlassChip(label, selectedTab == idx) { onSelectTab(idx) }
                }
                GlassChip("+ Thêm file", false) { actions.importAudio() }
            }
        }

        if (selectedTab == 0) {
            val collections = listOf(
                Triple("Bảng xếp hạng thịnh hành", "Việt Nam · ${state.trendingVn.size} bài hát") { onJumpHome() },
                Triple("Bài hát đã thích", "AES-256 Encrypted · ${state.vault.favorites.size} bài") { onSelectTab(2) },
                Triple("Đã tải Offline", "Music/AuraWave · 0ms · ${state.vault.offline.size} bài") { onSelectTab(1) },
                Triple("Nghe gần đây", "Lưu mã hóa trong Vault · ${state.vault.recent.size} bài") { onSelectTab(2) }
            )
            items(collections) { (title, sub, onClick) ->
                GlassSurface(Modifier.fillMaxWidth().clickable(onClick = onClick), cornerRadius = 16.dp) {
                    Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Box(
                            Modifier.size(44.dp).clip(RoundedCornerShape(11.dp))
                                .background(T.Elevated).border(1.dp, T.Border, RoundedCornerShape(11.dp)),
                            contentAlignment = Alignment.Center
                        ) {
                            Icon(Icons.Rounded.GraphicEq, null, Modifier.size(20.dp), tint = T.Mint)
                        }
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(title, color = T.Pearl, fontSize = 13.5.sp, fontWeight = FontWeight.Medium)
                            Text(sub, color = T.Slate, fontSize = 11.5.sp)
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
            Text(
                if (selectedTab == 2) "Bài hát đã thích" else "Lưu sẵn trên bộ nhớ điện thoại (Music/AuraWave)",
                color = T.Slate,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium
            )
        }
        if (listTracks.isEmpty()) {
            item { Text("Chưa có bài hát nào. Bấm nút Tải xuống ở bất kỳ bài hát nào để lưu về máy.", color = T.Muted, fontSize = 12.sp) }
        } else {
            items(listTracks, key = { "lib-${selectedTab}-${it.videoId}" }) { track ->
                TrackRow(
                    track = track,
                    rankPrefix = null,
                    active = track.videoId == state.current?.videoId,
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
    val shape = RoundedCornerShape(999.dp)
    Text(
        label,
        Modifier.clip(shape)
            .background(if (active) T.Active else T.Whisper)
            .border(1.dp, if (active) T.Specular else T.Border, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 7.dp),
        color = if (active) T.Pearl else T.Slate,
        fontSize = 12.sp,
        fontWeight = if (active) FontWeight.Medium else FontWeight.Normal
    )
}

@Composable
fun TrackRow(
    track: Track,
    rankPrefix: String?,
    active: Boolean,
    liked: Boolean,
    downloading: Boolean,
    onPlay: () -> Unit,
    onDownload: () -> Unit,
    onDelete: () -> Unit,
    onLike: () -> Unit
) {
    Row(
        Modifier.fillMaxWidth().height(58.dp).clip(RoundedCornerShape(12.dp))
            .background(if (active) T.Whisper else Color.Transparent)
            .clickable(onClick = onPlay)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (rankPrefix != null) {
            Text(rankPrefix, Modifier.width(24.dp), color = if (active) T.Mint else T.Muted, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
        }
        Artwork(track.coverUrl, Modifier.size(44.dp), corner = 10.dp)
        Column(Modifier.weight(1f).padding(horizontal = 12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(track.title, color = if (active) T.Mint else T.Pearl, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val sub = if (track.isCachedOffline) "${track.artist} · Offline 0ms" else track.artist
            Text(sub, color = T.Slate, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        IconButton(onClick = onLike, modifier = Modifier.size(34.dp)) {
            Icon(
                if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                "Yêu thích",
                Modifier.size(16.dp),
                tint = if (liked) T.Mint else T.Slate
            )
        }
        Spacer(Modifier.width(4.dp))
        GlassOfflineBtn(track.isCachedOffline, downloading, onDownload, onDelete)
    }
}

@Composable
private fun Artwork(url: String, modifier: Modifier, corner: androidx.compose.ui.unit.Dp = 12.dp) {
    val shape = RoundedCornerShape(corner)
    Box(modifier.clip(shape).background(T.Elevated).border(1.dp, T.Border, shape)) {
        if (url.isNotBlank()) {
            AsyncImage(
                model = url,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize()
            )
        } else {
            Icon(Icons.Rounded.MusicNote, null, Modifier.align(Alignment.Center).size(20.dp), tint = T.Muted)
        }
    }
}

@Composable
fun GlassOfflineBtn(cached: Boolean, downloading: Boolean, onDownload: () -> Unit, onDelete: () -> Unit) {
    Box(
        Modifier.size(34.dp).clip(CircleShape)
            .background(if (cached) T.Mint.copy(alpha = 0.12f) else T.Whisper)
            .border(1.dp, if (cached) T.Mint.copy(alpha = 0.35f) else T.Border, CircleShape)
            .clickable(enabled = !downloading) {
                if (cached) onDelete() else onDownload()
            },
        contentAlignment = Alignment.Center
    ) {
        when {
            downloading -> CircularProgressIndicator(Modifier.size(14.dp), color = T.Mint, strokeWidth = 1.8.dp)
            cached -> Icon(Icons.Rounded.DeleteOutline, "Xóa bài hát đã tải", Modifier.size(16.dp), tint = T.Mint)
            else -> Icon(Icons.Rounded.Download, "Tải về máy", Modifier.size(16.dp), tint = T.Slate)
        }
    }
}

@Composable
fun TasteCard(track: Track, reason: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    GlassSurface(modifier.clickable(onClick = onClick), cornerRadius = 16.dp) {
        Column(Modifier.padding(10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Artwork(track.coverUrl, Modifier.fillMaxWidth().aspectRatio(1f), corner = 12.dp)
            Text(track.title, color = T.Pearl, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(track.artist, color = T.Slate, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text("· $reason", color = T.Mint, fontSize = 10.sp, fontWeight = FontWeight.Medium, maxLines = 1)
        }
    }
}

@Composable
fun FloatingMiniPlayer(state: ScreenState, toggle: () -> Unit, open: () -> Unit) {
    val track = state.current ?: return
    val shape = RoundedCornerShape(18.dp)
    Box(
        Modifier.fillMaxWidth().clip(shape).background(T.Dock)
            .border(1.dp, T.Specular, shape).clickable(onClick = open)
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 9.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Artwork(track.coverUrl, Modifier.size(38.dp), corner = 10.dp)
            Column(Modifier.weight(1f).padding(horizontal = 11.dp)) {
                Text(track.title, color = T.Pearl, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    if (track.isCachedOffline) "${track.artist} · Offline 0ms" else track.artist,
                    color = T.Slate,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
            Box(
                Modifier.size(34.dp).clip(CircleShape).background(T.Elevated)
                    .border(1.dp, T.Specular, CircleShape).clickable(onClick = toggle),
                contentAlignment = Alignment.Center
            ) {
                Icon(
                    if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                    "Phát / Tạm dừng",
                    Modifier.size(18.dp),
                    tint = T.Pearl
                )
            }
        }
        val effDur = if (state.durationSec > 0.0) state.durationSec else track.durationSec.toDouble()
        val progress = if (effDur > 0.0) (state.positionSec / effDur).toFloat().coerceIn(0f, 1f) else 0f
        Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(2.dp).background(T.Elevated))
        Box(Modifier.align(Alignment.BottomStart).fillMaxWidth(progress).height(2.dp).background(T.Pearl.copy(alpha = 0.85f)))
    }
}

@Composable
fun FloatingTabDock(selected: String, onSelect: (String) -> Unit) {
    val items = listOf(
        Triple("HOME", "Khám phá", Icons.Rounded.Home),
        Triple("SEARCH", "Tìm kiếm", Icons.Rounded.Search),
        Triple("LIBRARY", "Thư viện", Icons.Rounded.LibraryMusic)
    )
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(999.dp))
            .background(T.Dock).border(1.dp, T.Border, RoundedCornerShape(999.dp))
            .padding(horizontal = 24.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        items.forEach { (key, label, icon) ->
            val active = selected == key
            Column(
                Modifier.clip(RoundedCornerShape(16.dp)).clickable { onSelect(key) }.padding(horizontal = 14.dp, vertical = 2.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Icon(icon, label, Modifier.size(20.dp), tint = if (active) T.Pearl else T.Muted)
                Box(Modifier.size(4.dp).background(if (active) T.Mint else Color.Transparent, CircleShape))
            }
        }
    }
}

@Composable
private fun LaunchIntro() {
    var visible by remember { mutableStateOf(true) }
    val opacity = remember { Animatable(1f) }
    val pulse = remember { Animatable(0f) }
    val motionEnabled = remember { android.animation.ValueAnimator.areAnimatorsEnabled() }
    if (visible) {
        LaunchedEffect(Unit) {
            if (motionEnabled) pulse.animateTo(1f, tween(1050)) else delay(200)
            opacity.animateTo(0f, tween(if (motionEnabled) 500 else 150))
            visible = false
        }
        Box(
            Modifier.fillMaxSize().graphicsLayer {
                alpha = opacity.value
                val scale = 1f + (1f - opacity.value) * .035f
                scaleX = scale
                scaleY = scale
            }.background(T.BgDeep)
                .clickable(enabled = opacity.value >= 0.95f) { visible = false }
                .semantics { contentDescription = "Bỏ qua mở đầu" },
            contentAlignment = Alignment.Center
        ) {
            Box(Modifier.size(240.dp).blur(28.dp).background(Brush.radialGradient(listOf(T.Mint.copy(alpha = .1f), T.BgDeep))))
            Canvas(Modifier.size(180.dp)) {
                if (motionEnabled) {
                    repeat(2) { index ->
                        val phase = ((pulse.value * 1.8f + index * .5f) % 1f)
                        drawCircle(T.Mint.copy(alpha = .22f * (1f - phase)), radius = 38.dp.toPx() + phase * 48.dp.toPx(), style = Stroke(1.dp.toPx()))
                    }
                }
            }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                GlassSurface(Modifier.size(76.dp), cornerRadius = 38.dp) {
                    Row(
                        Modifier.align(Alignment.Center),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        listOf(12, 20, 28, 20, 12).forEachIndexed { index, h ->
                            val factor = if (motionEnabled) .78f + .22f *
                                kotlin.math.sin(pulse.value * 12f + index * .8f).let { kotlin.math.abs(it) } else 1f
                            Box(
                                Modifier.width(2.2.dp).height((h * factor).dp)
                                    .background(if (index == 2) T.Mint else T.Pearl.copy(alpha = 0.85f), CircleShape)
                            )
                        }
                    }
                }
                Spacer(Modifier.height(18.dp))
                Text("AURAWAVE", color = T.Pearl, fontSize = 17.sp, letterSpacing = 4.5.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}
