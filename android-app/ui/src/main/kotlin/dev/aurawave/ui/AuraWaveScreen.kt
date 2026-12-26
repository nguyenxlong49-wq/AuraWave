package dev.aurawave.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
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
    val vault: VaultSummary = VaultSummary(emptyList(), emptyList(), emptyList())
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
}

private enum class Page { HOME, PLAYER, LYRICS, SEARCH, LIBRARY }

@Composable
fun AuraWaveScreen(state: ScreenState, actions: ScreenActions) {
    var page by remember { mutableStateOf(Page.HOME) }
    var libraryTab by remember { mutableStateOf(0) }
    AuraWaveTheme {
        Box(Modifier.fillMaxSize().background(T.BgDeep)) {
            Column(Modifier.fillMaxSize().padding(horizontal = 16.dp)) {
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    when (page) {
                        Page.HOME -> LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            item { PageTitle("Trang chủ", "AuraWave") }
                            state.home.forEach { section ->
                                item { Text(section.title, color = T.Pearl, fontSize = 20.sp, fontWeight = FontWeight.Medium) }
                                items(section.tracks, key = { section.title + it.videoId }) { track ->
                                    TrackRow(track, track == state.current, track in state.vault.favorites,
                                        { actions.playTrack(track, section.tracks) },
                                        { actions.downloadOffline(track) }, { actions.toggleFavorite(track) })
                                }
                            }
                        }
                        Page.PLAYER -> NowPlaying(state, actions) { page = Page.LYRICS }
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
                            PageTitle("Thư viện Vault", "Bộ sưu tập của bạn")
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                listOf("Đã thích", "Offline", "Gần đây").forEachIndexed { index, label ->
                                    GlassChip(label, libraryTab == index) { libraryTab = index }
                                }
                            }
                            val tracks = when (libraryTab) {
                                0 -> state.vault.favorites
                                1 -> state.vault.offline
                                else -> state.vault.recent
                            }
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
                if (state.current != null && page != Page.PLAYER && page != Page.LYRICS) {
                    FloatingMiniPlayer(state, actions::togglePlay) { page = Page.PLAYER }
                }
                FloatingTabDock(page.name, mapOf("HOME" to "Trang chủ", "SEARCH" to "Tìm kiếm", "LIBRARY" to "Thư viện")) {
                    page = Page.valueOf(it)
                }
            }
            LaunchIntro()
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
private fun FloatingMiniPlayer(state: ScreenState, toggle: () -> Unit, open: () -> Unit) {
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
private fun FloatingTabDock(selected: String, labels: Map<String, String>, onSelect: (String) -> Unit) {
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
private fun NowPlaying(state: ScreenState, actions: ScreenActions, openLyrics: () -> Unit) {
    val track = state.current
    Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center) {
        if (track == null) {
            Text("Chọn một bài hát để phát", color = T.Slate)
        } else {
            Artwork(track.coverUrl, Modifier.fillMaxWidth(.85f).aspectRatio(1f))
            Spacer(Modifier.height(20.dp))
            Text(track.title, color = T.Pearl, fontSize = 24.sp, fontWeight = FontWeight.SemiBold)
            Text(track.artist, color = T.Slate, fontSize = 16.sp)
            Slider(value = if (state.durationSec > 0) (state.positionSec / state.durationSec).toFloat().coerceIn(0f, 1f) else 0f,
                onValueChange = { actions.seekTo(it * state.durationSec) })
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = actions::skipPrev) { Icon(Icons.Rounded.SkipPrevious, "Bài trước", tint = T.Pearl) }
                IconButton(onClick = actions::togglePlay) { Icon(if (state.playing) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, "Phát", tint = T.Pearl) }
                IconButton(onClick = actions::skipNext) { Icon(Icons.Rounded.SkipNext, "Bài tiếp", tint = T.Pearl) }
                GlassOfflineBtn(track.isCachedOffline) { actions.downloadOffline(track) }
            }
            GlassChip("Lời Karaoke", false, openLyrics)
        }
    }
}

@Composable
private fun Karaoke(state: ScreenState, close: () -> Unit) {
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(vertical = 16.dp), horizontalArrangement = Arrangement.SpaceBetween) {
            Text("Lời Karaoke", color = T.Pearl, fontSize = 22.sp)
            Box(Modifier.alpha(.34f)) { GlassChip("Thu nhỏ", false, close) }
        }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(16.dp)) {
            items(state.lyrics) { line ->
                val index = state.lyrics.indexOf(line)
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
    if (visible) {
        LaunchedEffect(Unit) {
            delay(800)
            opacity.animateTo(0f, tween(350))
            visible = false
        }
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = opacity.value }.background(T.BgDeep)
            .clickable { visible = false }.semantics { contentDescription = "Bỏ qua mở đầu" },
            contentAlignment = Alignment.Center) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                GlassSurface(Modifier.size(76.dp)) {
                    Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                        listOf(14, 23, 32, 23, 14).forEach { h ->
                            Box(Modifier.width(2.dp).height(h.dp).background(T.Mint, CircleShape))
                        }
                    }
                }
                Spacer(Modifier.height(16.dp))
                Text("AURAWAVE", color = T.Pearl, letterSpacing = 4.sp, fontWeight = FontWeight.Medium)
            }
        }
    }
}
