package dev.aurawave.app

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue

/** Compact host used until the separate Glass UI module is integrated. */
@Composable
fun AuraWaveHost(
    controller: DeviceController,
    updater: AppUpdater? = null,
    onImportAudio: () -> Unit = {},
    onImportLyrics: () -> Unit = {}
) {
    val library by controller.library.collectAsState()
    val playback by controller.playback.collectAsState()
    Column {
        Text("AuraWave · Thư viện Offline")
        playback.track?.let {
            Text(it.title)
            Button(onClick = controller::togglePlay) { Text(if (playback.playing) "Tạm dừng" else "Phát") }
        }
        LazyColumn {
            items(library.offline, key = { it.videoId }) { track ->
                Button(onClick = { controller.playTrack(track, library.offline) }) {
                    Text("${track.title} · ${track.artist}")
                }
            }
        }
    }
}
