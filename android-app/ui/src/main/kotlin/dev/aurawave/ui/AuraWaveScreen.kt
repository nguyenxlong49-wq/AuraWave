package dev.aurawave.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Brush
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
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
    val videoId: String, val title: String, val artist: String, val album: String,
    val durationSec: Int, val coverUrl: String, val isCachedOffline: Boolean
)
data class LyricLine(val timeSec: Double, val text: String)
data class TasteSection(val title: String, val tracks: List<Track>)
data class VaultSummary(val favorites: List<Track>, val offline: List<Track>, val recent: List<Track>)
data class SearchSuggestionState(val query: String = "", val tracks: List<Track> = emptyList(), val keywords: List<String> = emptyList())
data class ScreenState(
    val current: Track? = null, val playing: Boolean = false,
    val positionSec: Double = 0.0, val durationSec: Double = 0.0,
    val home: List<TasteSection> = emptyList(), val lyrics: List<LyricLine> = emptyList(),
    val search: SearchSuggestionState = SearchSuggestionState(),
    val vault: VaultSummary = VaultSummary(emptyList(), emptyList(), emptyList()),
    val trendingVn: List<Track> = emptyList(),
    val taste: List<Track> = emptyList()
)

interface ScreenActions {
    fun playTrack(track: Track, queue: List<Track>)
    fun togglePlay()
    fun seekTo(sec: Double)
    fun skipNext()
    fun skipPrev()
    fun search(query: String)
    fun downloadOffline(track: Track)
    fun toggleFavorite(track: Track)
    fun importAudio() {}
    fun importLyrics() {}
}

private enum class Page { HOME, PLAYER, LYRICS, SEARCH, LIBRARY }

@Composable
fun AuraWaveScreen(state: ScreenState, actions: ScreenActions) {
    var page by remember { mutableStateOf(Page.HOME) }
    var lastTab by remember { mutableStateOf(Page.HOME) }
    var libraryTab by remember { mutableStateOf(0) }
    AuraWaveTheme {
        Box(Modifier.fillMaxSize().background(T.BgDeep)) {
            Column(Modifier.fillMaxSize().systemBarsPadding().padding(horizontal = 16.dp)) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    when (page) {
                        Page.HOME -> LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            item { PageTitle("Trang chủ", "Chào mừng đến với AuraWave") }
                            item {
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    GlassChip("Khám phá", true) { }
                                    GlassChip("Đã thích", false) { page = Page.LIBRARY; libraryTab = 0 }
                                    GlassChip("Offline", false) { page = Page.LIBRARY; libraryTab = 1 }
                                }
                            }
                            item { Text("Hợp gu của bạn", color = T.Pearl, fontSize = 20.sp, fontWeight = FontWeight.Medium) }
                            if (state.taste.isEmpty()) {
                                item { Text("Thêm nhạc để bắt đầu khám phá.", color = T.Slate, fontSize = 13.sp) }
                            } else {
                                items(state.taste, key = { "taste-" + it.videoId }) { track ->
                                    TasteCard(track, "của bạn") { actions.playTrack(track, state.taste) }
                                }
                            }
                            item { Text("Top 20 Thịnh hành VN", color = T.Pearl, fontSize = 20.sp, fontWeight = FontWeight.Medium) }
                            if (state.trendingVn.isEmpty()) {
                                item { Text("Chưa có dữ liệu bảng xếp hạng.", color = T.Slate, fontSize = 13.sp) }
                            } else {
                                items(state.trendingVn.take(20), key = { "chart-" + it.videoId }) { track ->
                                    TrackRow(track, track == state.current, track in state.vault.favorites,
                                        { actions.playTrack(track, state.trendingVn.take(20)) },
                                        { actions.downloadOffline(track) }, { actions.toggleFavorite(track) })
                                }
                            }
                            state.home.forEach { section ->
                                item { Text(section.title, color = T.Pearl, fontSize = 20.sp, fontWeight = FontWeight.Medium) }
                                items(section.tracks, key = { section.title + it.videoId }) { track ->
                                    TrackRow(track, track == state.current, track in state.vault.favorites,
                                        { actions.playTrack(track, section.tracks) },
                                        { actions.downloadOffline(track) }, { actions.toggleFavorite(track) })
                                }
                            }
                        }
                        Page.PLAYER -> NowPlaying(state, actions, onClose = { page = lastTab }, openLyrics = { page = Page.LYRICS })
                        Page.LYRICS -> Karaoke(state) { page = Page.PLAYER }
                        Page.SEARCH -> Column {
                            PageTitle("Tìm kiếm", "Tìm bài hát hoặc nghệ sĩ")
                            OutlinedTextField(
                                value = state.search.query, onValueChange = actions::search,
                                modifier = Modifier.fillMaxWidth(), singleLine = true,
                                placeholder = { Text("Nhập một ký tự để tìm") },
                                leadingIcon = { Icon(Icons.Rounded.Search, null) },
                                shape = RoundedCornerShape(24.dp)
                            )
                            Row(Modifier.padding(vertical = 8.dp)) { GlassChip("Chỉ bản gốc", true) { } }
                            if (state.search.query.isBlank()) {
                                Text("Tâm trạng", color = T.Pearl, fontSize = 18.sp)
                                MoodGrid(actions::search)
                            }
                            LazyColumn {
                                items(state.search.keywords) { word ->
                                    GlassChip(word, false) { actions.search(word) }
                                }
                                items(state.search.tracks, key = { it.videoId }) { track ->
                                    TrackRow(track, track == state.current, track in state.vault.favorites,
                                        { actions.playTrack(track, state.search.tracks) },
                                        { actions.downloadOffline(track) }, { actions.toggleFavorite(track) })
                                }
                            }
                        }
                        Page.LIBRARY -> Column {
                            PageTitle("Thư viện Vault", "AES-256-GCM · Bộ sưu tập của bạn")
                            Row(
                                Modifier.horizontalScroll(rememberScrollState()).padding(bottom = 8.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                GlassChip("+ Thêm nhạc", false) { actions.importAudio() }
                                GlassChip("+ Nhập lời LRC", false) { actions.importLyrics() }
                            }
                            Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                listOf("Đã thích", "Offline", "Gần đây", "Tất cả").forEachIndexed { index, label ->
                                    GlassChip(label, libraryTab == index) { libraryTab = index }
                                }
                            }
                            val tracks = when (libraryTab) {
                                0 -> state.vault.favorites
                                1 -> state.vault.offline
                                2 -> state.vault.recent
                                else -> (state.vault.favorites + state.vault.offline + state.vault.recent).distinctBy { it.videoId }
                            }
                            Text("${tracks.size} bài hát", color = T.Slate, fontSize = 12.sp, modifier = Modifier.padding(vertical = 8.dp))
                            LazyColumn {
                                items(tracks, key = { it.videoId }) { track ->
                                    TrackRow(track, track == state.current, track in state.vault.favorites,
                                        { actions.playTrack(track, tracks) },
                                        { actions.downloadOffline(track) }, { actions.toggleFavorite(track) })
                                }
                            }
                        }
                    }
                }
                if (page != Page.PLAYER && page != Page.LYRICS) {
                    if (state.current != null) {
                        FloatingMiniPlayer(state, actions::togglePlay) {
                            lastTab = page
                            page = Page.PLAYER
                        }
                    }
                    FloatingTabDock(page.name, mapOf("HOME" to "Trang chủ", "SEARCH" to "Tìm kiếm", "LIBRARY" to "Thư viện")) {
                        val next = Page.valueOf(it)
                        lastTab = next
                        page = next
                    }
                }
            }
            LaunchIntro()
        }
    }
}

@Composable
private fun MoodGrid(search: (String) -> Unit) {
    val moods = listOf("Chill", "V-Pop", "Acoustic", "Jazz", "Lofi", "R&B")
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        moods.chunked(2).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { mood ->
                    GlassSurface(Modifier.weight(1f).height(56.dp).clickable { search(mood) }) {
                        Text(mood, Modifier.align(Alignment.Center), color = T.Pearl, fontSize = 14.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun PageTitle(title: String, subtitle: String) {
    Column(Modifier.padding(vertical = 20.dp)) {
        Text(subtitle, color = T.Slate, fontSize = 13.sp)
        Text(title, color = T.Pearl, fontSize = 30.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
fun GlassChip(label: String, active: Boolean, onClick: () -> Unit) {
    val shape = RoundedCornerShape(50)
    Text(label, Modifier.clip(shape).background(if (active) T.Active else T.Whisper)
        .border(1.dp, if (active) T.Specular else T.Border, shape).clickable(onClick = onClick)
        .padding(horizontal = 14.dp, vertical = 8.dp),
        color = if (active) T.Pearl else T.Slate, fontSize = 13.sp)
}

@Composable
fun TrackRow(track: Track, active: Boolean, liked: Boolean, onPlay: () -> Unit, onDownload: () -> Unit, onLike: () -> Unit) {
    Row(Modifier.fillMaxWidth().height(56.dp).clip(RoundedCornerShape(12.dp))
        .background(if (active) T.Whisper else T.BgDeep).clickable(onClick = onPlay),
        verticalAlignment = Alignment.CenterVertically) {
        Artwork(track.coverUrl, Modifier.size(44.dp))
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Text(track.title, color = if (active) T.Mint else T.Pearl, fontSize = 14.sp,
                fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(track.artist, color = T.Slate, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        IconButton(onClick = onLike) {
            Icon(if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                "Yêu thích", tint = if (liked) T.Mint else T.Slate)
        }
        GlassOfflineBtn(track.isCachedOffline, onDownload)
    }
}

@Composable
private fun Artwork(url: String, modifier: Modifier) {
    AsyncImage(url, null, modifier.clip(RoundedCornerShape(10.dp)).background(T.Elevated)
        .border(1.dp, T.Border, RoundedCornerShape(10.dp)))
}

@Composable
fun GlassOfflineBtn(cached: Boolean, onClick: () -> Unit) {
    Box(Modifier.size(36.dp).clip(CircleShape).background(T.Whisper).border(1.dp, T.Border, CircleShape)
        .clickable(enabled = !cached, onClick = onClick), contentAlignment = Alignment.Center) {
        Icon(if (cached) Icons.Rounded.Check else Icons.Rounded.Download, "Tải Offline",
            Modifier.size(18.dp), tint = if (cached) T.Mint else T.Slate)
    }
}

@Composable
fun TasteCard(track: Track, reason: String, onClick: () -> Unit) {
    GlassSurface(Modifier.fillMaxWidth().clickable(onClick = onClick)) {
        Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Artwork(track.coverUrl, Modifier.size(64.dp))
            Column(Modifier.padding(start = 12.dp)) {
                Text(track.title, color = T.Pearl, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                Text(track.artist, color = T.Slate, fontSize = 11.sp)
                Text("· Hợp gu $reason", color = T.Mint, fontSize = 10.sp)
            }
        }
    }
}

@Composable
fun FloatingMiniPlayer(state: ScreenState, toggle: () -> Unit, open: () -> Unit) {
    val track = state.current ?: return
    val shape = RoundedCornerShape(18.dp)
    Box(Modifier.fillMaxWidth().padding(vertical = 6.dp).clip(shape).background(T.Dock)
        .border(1.dp, T.Specular, shape).clickable(onClick = open)) {
        Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Artwork(track.coverUrl, Modifier.size(38.dp))
            Column(Modifier.weight(1f).padding(horizontal = 10.dp)) {
                Text(track.title, color = T.Pearl, fontSize = 14.sp, maxLines = 1)
                Text(track.artist, color = T.Slate, fontSize = 12.sp, maxLines = 1)
            }
            IconButton(onClick = toggle) {
                Icon(if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, "Phát / tạm dừng", tint = T.Pearl)
            }
        }
        val progress = if (state.durationSec > 0) (state.positionSec / state.durationSec).toFloat().coerceIn(0f, 1f) else 0f
        Box(Modifier.align(Alignment.BottomStart).fillMaxWidth(progress).height(2.dp).background(T.Mint))
    }
}

@Composable
fun FloatingTabDock(selected: String, labels: Map<String, String>, onSelect: (String) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(bottom = 8.dp).clip(RoundedCornerShape(24.dp))
        .background(T.Dock).border(1.dp, T.Border, RoundedCornerShape(24.dp)).padding(6.dp),
        horizontalArrangement = Arrangement.SpaceEvenly) {
        labels.forEach { (key, label) ->
            val icon = when (key) {
                "HOME" -> Icons.Rounded.Home
                "SEARCH" -> Icons.Rounded.Search
                else -> Icons.Rounded.LibraryMusic
            }
            Column(Modifier.clip(RoundedCornerShape(18.dp)).clickable { onSelect(key) }
                .padding(horizontal = 14.dp, vertical = 6.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Icon(icon, label, tint = if (selected == key) T.Pearl else T.Slate)
                Text(label, color = T.Slate, fontSize = 11.sp)
                if (selected == key) Box(Modifier.size(4.dp).background(T.Mint, CircleShape))
            }
        }
    }
}

@Composable
private fun NowPlaying(
    state: ScreenState,
    actions: ScreenActions,
    onClose: () -> Unit,
    openLyrics: () -> Unit
) {
    val track = state.current
    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
        Row(
            Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                Modifier.size(36.dp).clip(CircleShape).background(T.Whisper)
                    .border(1.dp, T.Border, CircleShape).clickable(onClick = onClose),
                contentAlignment = Alignment.Center
            ) {
                Icon(Icons.Rounded.KeyboardArrowDown, "Thu gọn", tint = T.Pearl)
            }
            Text("ĐÀI PHÁT HỢP GU", color = T.Slate, fontSize = 11.sp, letterSpacing = 1.5.sp)
            if (track != null) GlassOfflineBtn(track.isCachedOffline) { actions.downloadOffline(track) }
            else Spacer(Modifier.size(36.dp))
        }
        Column(
            Modifier.weight(1f).fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center
        ) {
            if (track == null) {
                Text("Chọn một bài hát để phát", color = T.Slate)
            } else {
                Artwork(track.coverUrl, Modifier.fillMaxWidth(.85f).aspectRatio(1f))
                Spacer(Modifier.height(20.dp))
                Text(track.title, color = T.Pearl, fontSize = 24.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(track.artist, color = T.Slate, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Slider(value = if (state.durationSec > 0) (state.positionSec / state.durationSec).toFloat().coerceIn(0f, 1f) else 0f,
                    onValueChange = { actions.seekTo(it * state.durationSec) })
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    IconButton(onClick = actions::skipPrev) { Icon(Icons.Rounded.SkipPrevious, "Bài trước", tint = T.Pearl) }
                    IconButton(onClick = actions::togglePlay) { Icon(if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, "Phát", tint = T.Pearl) }
                    IconButton(onClick = actions::skipNext) { Icon(Icons.Rounded.SkipNext, "Bài tiếp", tint = T.Pearl) }
                }
                Spacer(Modifier.height(8.dp))
                GlassChip("Lời Karaoke", false, openLyrics)
                state.lyrics.lastOrNull { it.timeSec <= state.positionSec }?.let { line ->
                    Text(line.text, Modifier.padding(12.dp), color = T.Slate, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

@Composable
private fun Karaoke(state: ScreenState, close: () -> Unit) {
    val listState = rememberLazyListState()
    val activeIndex = state.lyrics.indexOfLast { it.timeSec <= state.positionSec }
    LaunchedEffect(activeIndex) {
        if (activeIndex >= 0) listState.animateScrollToItem(activeIndex)
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(vertical = 16.dp), horizontalArrangement = Arrangement.SpaceBetween) {
            Text("Lời Karaoke", color = T.Pearl, fontSize = 22.sp)
            Box(Modifier.alpha(.34f)) { GlassChip("Thu nhỏ", false, close) }
        }
        LazyColumn(state = listState, verticalArrangement = Arrangement.spacedBy(16.dp)) {
            itemsIndexed(state.lyrics) { index, line ->
                val active = state.positionSec >= line.timeSec &&
                    (index == state.lyrics.lastIndex || state.positionSec < state.lyrics[index + 1].timeSec)
                Text(line.text, color = if (active) T.Mint else T.Slate,
                    fontSize = 23.sp, fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal)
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
        Box(Modifier.fillMaxSize().graphicsLayer {
            alpha = opacity.value
            val scale = 1f + (1f - opacity.value) * .035f
            scaleX = scale
            scaleY = scale
        }.background(T.BgDeep)
            .clickable(enabled = opacity.value >= 0.95f) { visible = false }
            .semantics { contentDescription = "Bỏ qua mở đầu" },
            contentAlignment = Alignment.Center) {
            Box(Modifier.size(220.dp).blur(24.dp).background(
                Brush.radialGradient(listOf(T.Mint.copy(alpha = .09f), T.BgDeep))
            ))
            Canvas(Modifier.size(180.dp)) {
                if (motionEnabled) {
                    repeat(2) { index ->
                        val phase = ((pulse.value * 1.8f + index * .5f) % 1f)
                        drawCircle(T.Mint.copy(alpha = .22f * (1f - phase)),
                            radius = 38.dp.toPx() + phase * 48.dp.toPx(), style = Stroke(1.dp.toPx()))
                    }
                }
            }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                GlassSurface(Modifier.size(76.dp)) {
                    Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                        listOf(14, 23, 32, 23, 14).forEachIndexed { index, h ->
                            val factor = if (motionEnabled) .78f + .22f *
                                kotlin.math.sin(pulse.value * 12f + index * .8f).let { kotlin.math.abs(it) } else 1f
                            Box(Modifier.width(2.dp).height((h * factor).dp).background(T.Mint, CircleShape))
                        }
                    }
                }
                Spacer(Modifier.height(16.dp))
                Text("AURAWAVE", color = T.Pearl, letterSpacing = 4.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}
