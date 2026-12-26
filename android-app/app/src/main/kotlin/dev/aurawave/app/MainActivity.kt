package dev.aurawave.app

import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts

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
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT)
        )
        controller = DeviceController(this)
        setContent {
            AuraWaveHost(
                controller = controller,
                onImportAudio = { selectAudio.launch(arrayOf("audio/*")) },
                onImportLyrics = { selectLyrics.launch(arrayOf("text/*", "application/octet-stream")) }
            )
        }
    }
    override fun onDestroy() {
        controller.close()
        super.onDestroy()
    }
}
