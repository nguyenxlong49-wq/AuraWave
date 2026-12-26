package dev.aurawave.app

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.ui.Modifier

class MainActivity : ComponentActivity() {
    private lateinit var controller: DeviceController
    private val selectAudio = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) controller.importAudio(uri)
    }
    private val selectLyrics = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) controller.importLyrics(uri)
    }
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        controller = DeviceController(this)
        setContent {
            Column(Modifier.fillMaxSize()) {
                TextButton(onClick = { selectAudio.launch(arrayOf("audio/*")) }) {
                    Text("Thêm tệp âm thanh")
                }
                TextButton(onClick = { selectLyrics.launch(arrayOf("text/*", "application/octet-stream")) }) {
                    Text("Thêm lời LRC cho bài đang phát")
                }
                Box(Modifier.weight(1f)) { AuraWaveHost(controller) }
            }
        }
    }
    override fun onDestroy() {
        controller.close()
        super.onDestroy()
    }
}
