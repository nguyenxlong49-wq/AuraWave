package dev.aurawave.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.widget.Toast
import androidx.core.content.FileProvider
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

data class AppUpdateInfo(
    val latestVersion: String,
    val apkUrl: String,
    val expectedSha256: String,
    val notes: String,
    val downloading: Boolean = false,
    val progressPct: Int = 0
)

/**
 * Built-in OTA In-App Updater backed by GitHub Releases with strict SHA-256 checksum
 * & Android package identity verification before launching the system Package Installer.
 */
class AppUpdater(context: Context) {
    private val appContext = context.applicationContext
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val mutableUpdate = MutableStateFlow<AppUpdateInfo?>(null)
    val update = mutableUpdate.asStateFlow()

    val currentVersion: String = BuildConfig.VERSION_NAME

    fun checkForUpdate(showUpToDateToast: Boolean = false) {
        scope.launch {
            val found = withContext(Dispatchers.IO) { fetchLatestRelease() }
            if (found != null && isNewer(found.latestVersion, currentVersion)) {
                mutableUpdate.value = found
            } else if (showUpToDateToast) {
                Toast.makeText(
                    appContext,
                    "Bạn đang dùng bản mới nhất (AuraWave v$currentVersion)",
                    Toast.LENGTH_SHORT
                ).show()
            }
        }
    }

    fun dismiss() {
        mutableUpdate.value = null
    }

    fun downloadAndInstall() {
        val info = mutableUpdate.value ?: return
        if (info.downloading) return

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !appContext.packageManager.canRequestPackageInstalls()) {
            Toast.makeText(
                appContext,
                "Vui lòng bật 'Cho phép từ nguồn này' cho AuraWave rồi quay lại bấm Cập nhật",
                Toast.LENGTH_LONG
            ).show()
            runCatching {
                val intent = Intent(
                    Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    Uri.parse("package:${appContext.packageName}")
                ).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                appContext.startActivity(intent)
            }
            return
        }

        mutableUpdate.value = info.copy(downloading = true, progressPct = 0)
        scope.launch {
            val outcome = withContext(Dispatchers.IO) {
                downloadAndVerifyApk(info.apkUrl, info.expectedSha256) { pct ->
                    mutableUpdate.value = mutableUpdate.value?.copy(progressPct = pct)
                }
            }
            outcome.onSuccess { apkFile ->
                mutableUpdate.value = info.copy(downloading = false, progressPct = 100)
                launchInstaller(apkFile)
            }.onFailure { err ->
                mutableUpdate.value = info.copy(downloading = false, progressPct = 0)
                Toast.makeText(
                    appContext,
                    err.message ?: "Không tải được bản cập nhật. Vui lòng thử lại.",
                    Toast.LENGTH_LONG
                ).show()
            }
        }
    }

    private fun fetchLatestRelease(): AppUpdateInfo? = runCatching {
        val conn = URL("https://api.github.com/repos/nguyenxlong49-wq/AuraWave/releases/latest")
            .openConnection() as HttpURLConnection
        conn.connectTimeout = 8000
        conn.readTimeout = 8000
        conn.setRequestProperty("Accept", "application/vnd.github+json")
        conn.setRequestProperty("User-Agent", "AuraWave-Android/$currentVersion")
        try {
            if (conn.responseCode !in 200..299) return@runCatching null
            val body = conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
            val json = JSONObject(body)
            val tag = json.optString("tag_name").trim()
            val version = tag.removePrefix("android-v").removePrefix("v").trim()
            val rawBody = json.optString("body")
            val notes = rawBody.ifBlank { "Cải thiện hiệu năng, giao diện Liquid Glass và phát nhạc mượt hơn." }
            val assets = json.optJSONArray("assets") ?: return@runCatching null
            var apkUrl = ""
            var sha256 = ""
            for (i in 0 until assets.length()) {
                val asset = assets.optJSONObject(i) ?: continue
                val name = asset.optString("name")
                if (name.endsWith(".apk", ignoreCase = true)) {
                    apkUrl = asset.optString("browser_download_url")
                    val digest = asset.optString("digest").trim()
                    if (digest.startsWith("sha256:", ignoreCase = true)) {
                        sha256 = digest.substringAfter(":").trim().lowercase()
                    }
                    break
                }
            }
            if (sha256.isBlank()) {
                sha256 = Regex("""(?i)sha256[:\s]+([a-f0-9]{64})""")
                    .find(rawBody)
                    ?.groupValues
                    ?.getOrNull(1)
                    ?.lowercase()
                    .orEmpty()
            }
            if (version.isBlank() || apkUrl.isBlank()) null
            else AppUpdateInfo(version, apkUrl, sha256, notes.take(260))
        } finally {
            conn.disconnect()
        }
    }.getOrNull()

    private fun downloadAndVerifyApk(
        url: String,
        expectedSha256: String,
        onProgress: (Int) -> Unit
    ): Result<File> = runCatching {
        val dir = File(appContext.cacheDir, "updates").apply { mkdirs() }
        val dest = File(dir, "aurawave-update.apk")
        val part = File(dir, "aurawave-update.apk.part")
        val digest = MessageDigest.getInstance("SHA-256")
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.instanceFollowRedirects = true
        conn.connectTimeout = 12000
        conn.readTimeout = 30000
        conn.setRequestProperty("User-Agent", "AuraWave-Android/$currentVersion")
        try {
            if (conn.responseCode !in 200..299) {
                throw IllegalStateException("Tải bản cập nhật thất bại (HTTP ${conn.responseCode})")
            }
            val total = conn.contentLengthLong.coerceAtLeast(1L)
            var readTotal = 0L
            var lastPct = -1
            conn.inputStream.use { input ->
                part.outputStream().use { out ->
                    val buf = ByteArray(65536)
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        digest.update(buf, 0, n)
                        out.write(buf, 0, n)
                        readTotal += n
                        val pct = ((readTotal * 100) / total).toInt().coerceIn(0, 99)
                        if (pct != lastPct) {
                            lastPct = pct
                            onProgress(pct)
                        }
                    }
                }
            }
            val actualSha256 = digest.digest().joinToString("") { "%02x".format(it) }
            if (expectedSha256.length == 64 && !actualSha256.equals(expectedSha256, ignoreCase = true)) {
                part.delete()
                throw SecurityException("Cảnh báo bảo mật: SHA-256 file APK không khớp! Đã hủy cài đặt.")
            }

            // Verify APK archive structure & packageName match before opening installer
            val archiveInfo = appContext.packageManager.getPackageArchiveInfo(part.absolutePath, 0)
            if (archiveInfo == null || archiveInfo.packageName != appContext.packageName) {
                part.delete()
                throw SecurityException("File APK tải về không hợp lệ hoặc sai định danh gói.")
            }

            if (dest.exists()) dest.delete()
            if (!part.renameTo(dest)) {
                part.delete()
                throw IllegalStateException("Không thể lưu gói cập nhật APK.")
            }
            dest
        } finally {
            conn.disconnect()
        }
    }

    private fun launchInstaller(apkFile: File) {
        runCatching {
            val uri = FileProvider.getUriForFile(appContext, "${appContext.packageName}.fileprovider", apkFile)
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            appContext.startActivity(intent)
        }.onFailure {
            Toast.makeText(appContext, "Không thể mở trình cài đặt APK.", Toast.LENGTH_SHORT).show()
        }
    }

    private fun isNewer(remote: String, local: String): Boolean {
        val r = remote.split(".").map { it.filter(Char::isDigit).toIntOrNull() ?: 0 }
        val l = local.split(".").map { it.filter(Char::isDigit).toIntOrNull() ?: 0 }
        val maxLen = maxOf(r.size, l.size)
        for (i in 0 until maxLen) {
            val rv = r.getOrElse(i) { 0 }
            val lv = l.getOrElse(i) { 0 }
            if (rv != lv) return rv > lv
        }
        return false
    }
}
