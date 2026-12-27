package dev.aurawave.app

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import dev.aurawave.core.YouTubeMusicClient
import java.io.File
import java.io.IOException

/**
 * Background Media3 Session Service owning the full playback queue!
 * Uses `ResolvingDataSource` to resolve `aurawave://track/<videoId>` URIs lazily on ExoPlayer's
 * loader thread (0ms local offline file first, then rotating multi-client Innertube stream URL),
 * enabling native Lock Screen, Notification, and Bluetooth Next/Prev/Auto-Advance even when UI is closed.
 */
class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null

    private fun findOfflineFile(videoId: String): File? {
        val dir = File(filesDir, "offline_audio")
        for (ext in listOf("m4a", "webm", "audio")) {
            val f = File(dir, "$videoId.$ext")
            if (f.isFile && f.length() > 32 * 1024) return f
        }
        return null
    }

    @OptIn(UnstableApi::class)
    override fun onCreate() {
        super.onCreate()
        val httpFactory = DefaultHttpDataSource.Factory()
            .setUserAgent(YouTubeMusicClient.STREAM_USER_AGENT)
            .setAllowCrossProtocolRedirects(true)
            .setConnectTimeoutMs(12000)
            .setReadTimeoutMs(15000)
            .setDefaultRequestProperties(mapOf("Origin" to "https://www.youtube.com"))

        val baseFactory = DefaultDataSource.Factory(this, httpFactory)
        val resolvingFactory = ResolvingDataSource.Factory(baseFactory) { dataSpec: DataSpec ->
            val uri = dataSpec.uri
            if (uri.scheme != "aurawave") {
                return@Factory dataSpec
            }
            val videoId = uri.host?.takeIf { it.isNotBlank() }
                ?: uri.lastPathSegment.orEmpty()

            // Tier 0: Local offline file -> 0ms!
            val localFile = findOfflineFile(videoId)
            if (localFile != null) {
                return@Factory dataSpec.buildUpon()
                    .setUri(Uri.fromFile(localFile))
                    .build()
            }

            // Tier 1: Rotating multi-client Innertube resolution with matching User-Agent
            val resolved = YouTubeMusicClient.resolveStreamBlocking(videoId)
                ?: throw IOException(
                    YouTubeMusicClient.lastErrorFor(videoId)
                        ?: "Không thể giải mã luồng phát cho $videoId"
                )

            val mergedHeaders = HashMap(dataSpec.httpRequestHeaders)
            mergedHeaders["User-Agent"] = resolved.userAgent
            mergedHeaders["Origin"] = "https://www.youtube.com"
            dataSpec.buildUpon()
                .setUri(Uri.parse(resolved.url))
                .setHttpRequestHeaders(mergedHeaders)
                .build()
        }

        val audioAttrs = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()

        val exoPlayer = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(resolvingFactory))
            .setAudioAttributes(audioAttrs, true)
            .setHandleAudioBecomingNoisy(true)
            .build()

        session = MediaSession.Builder(this, exoPlayer).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onDestroy() {
        session?.run {
            player.release()
            release()
        }
        session = null
        super.onDestroy()
    }
}
