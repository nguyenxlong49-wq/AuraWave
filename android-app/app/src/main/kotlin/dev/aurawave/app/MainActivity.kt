package dev.aurawave.app

import android.content.Context
import android.graphics.Color
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts

/**
 * Process-scoped runtime holder bound strictly to `applicationContext`:
 * Preserves active queue, MediaController binding, search state, and OTA download progress
 * seamlessly across screen rotations and configuration changes with zero Activity leak.
 */
object AuraWaveRuntime {
    @Volatile
    private var controllerInstance: DeviceController? = null

    @Volatile
    private var updaterInstance: AppUpdater? = null

    @Volatile
    private var initialUpdateChecked = false

    fun controller(context: Context): DeviceController {
        return controllerInstance ?: synchronized(this) {
            controllerInstance ?: DeviceController(context.applicationContext).also {
                controllerInstance = it
            }
        }
    }

    fun updater(context: Context): AppUpdater {
        return updaterInstance ?: synchronized(this) {
            updaterInstance ?: AppUpdater(context.applicationContext).also {
                updaterInstance = it
                if (!initialUpdateChecked) {
                    initialUpdateChecked = true
                    it.checkForUpdate(showUpToDateToast = false)
                }
            }
        }
    }
}

class MainActivity : ComponentActivity() {
    private val controller: DeviceController by lazy { AuraWaveRuntime.controller(applicationContext) }
    private val updater: AppUpdater by lazy { AuraWaveRuntime.updater(applicationContext) }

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
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            window.isNavigationBarContrastEnforced = false
        }
        configureAdaptiveHighRefreshRate()
        // Touch lazy singletons so background MediaSession + OTA check warm up immediately
        val activeController = controller
        val activeUpdater = updater

        setContent {
            AuraWaveHost(
                controller = activeController,
                updater = activeUpdater,
                onImportAudio = { selectAudio.launch(arrayOf("audio/*")) },
                onImportLyrics = { selectLyrics.launch(arrayOf("text/*", "application/octet-stream")) }
            )
        }
    }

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
}
