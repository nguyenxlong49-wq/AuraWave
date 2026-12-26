package dev.aurawave.app

import android.graphics.Color
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts

class MainActivity : ComponentActivity() {
    private lateinit var controller: DeviceController
    private lateinit var updater: AppUpdater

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
        // Remove opaque scrim behind 3-button / gesture nav bar so Liquid Glass renders edge-to-edge
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isNavigationBarContrastEnforced = false
        }
        configureAdaptiveHighRefreshRate()
        controller = DeviceController(this)
        updater = AppUpdater(this).also { it.checkForUpdate(showUpToDateToast = false) }
        setContent {
            AuraWaveHost(
                controller = controller,
                updater = updater,
                onImportAudio = { selectAudio.launch(arrayOf("audio/*")) },
                onImportLyrics = { selectLyrics.launch(arrayOf("text/*", "application/octet-stream")) }
            )
        }
    }

    /**
     * Enables smooth adaptive high refresh rate (60Hz / 90Hz / 120Hz / 144Hz) matching the
     * device's native display resolution so Liquid Glass animations & scrolling run buttery smooth.
     */
    private fun configureAdaptiveHighRefreshRate() {
        runCatching {
            val activeDisplay = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) display else null
            val currentMode = activeDisplay?.mode ?: return
            val bestMode = activeDisplay.supportedModes
                .filter {
                    it.physicalWidth == currentMode.physicalWidth &&
                        it.physicalHeight == currentMode.physicalHeight
                }
                .maxByOrNull { it.refreshRate }
                ?: currentMode

            val attrs = window.attributes
            attrs.preferredDisplayModeId = bestMode.modeId
            attrs.preferredRefreshRate = bestMode.refreshRate
            window.attributes = attrs
        }
    }

    override fun onDestroy() {
        updater.close()
        controller.close()
        super.onDestroy()
    }
}
