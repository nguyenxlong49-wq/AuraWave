package dev.aurawave.core

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * OWASP MASVS-STORAGE & MASVS-CRYPTO compliant AES-256-GCM encrypted document vault.
 * Master key is sealed inside AndroidKeyStore (hardware-backed when available).
 */
class EncryptedVault(
    private val vaultFile: File,
    private val keyProvider: () -> SecretKey = { getOrCreateAndroidKeyStoreKey() }
) {
    private val random = SecureRandom()

    fun save(summary: VaultSummary) {
        val payload = JSONObject().apply {
            put("favorites", encodeTracks(summary.favorites))
            put("recent", encodeTracks(summary.recent))
        }.toString().toByteArray(Charsets.UTF_8)

        val iv = ByteArray(IV_BYTES).also { random.nextBytes(it) }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, keyProvider(), GCMParameterSpec(TAG_BITS, iv))
        cipher.updateAAD(AAD)
        val ciphertext = cipher.doFinal(payload)

        vaultFile.parentFile?.mkdirs()
        val tmp = File(vaultFile.parentFile, "${vaultFile.name}.tmp")
        val packet = ByteBuffer.allocate(1 + IV_BYTES + ciphertext.size)
            .put(FORMAT_VERSION)
            .put(iv)
            .put(ciphertext)
            .array()
        tmp.writeBytes(packet)
        if (!tmp.renameTo(vaultFile)) {
            vaultFile.writeBytes(packet)
            tmp.delete()
        }
    }

    fun load(): VaultSummary {
        if (!vaultFile.exists()) return VaultSummary()
        val raw = vaultFile.readBytes()
        if (raw.size <= 1 + IV_BYTES || raw[0] != FORMAT_VERSION) {
            throw SecurityException("Unsupported or corrupted AuraWave vault header")
        }
        val iv = raw.copyOfRange(1, 1 + IV_BYTES)
        val ciphertext = raw.copyOfRange(1 + IV_BYTES, raw.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, keyProvider(), GCMParameterSpec(TAG_BITS, iv))
        cipher.updateAAD(AAD)
        val plain = cipher.doFinal(ciphertext).toString(Charsets.UTF_8)
        val root = JSONObject(plain)
        return VaultSummary(
            favorites = decodeTracks(root.optJSONArray("favorites")),
            offline = emptyList(),
            recent = decodeTracks(root.optJSONArray("recent"))
        )
    }

    private fun encodeTracks(tracks: List<Track>): JSONArray = JSONArray().apply {
        tracks.forEach { t ->
            put(JSONObject().apply {
                put("videoId", t.videoId)
                put("title", t.title)
                put("artist", t.artist)
                put("album", t.album)
                put("durationSec", t.durationSec)
                put("coverUrl", t.coverUrl)
                put("isCachedOffline", t.isCachedOffline)
                put("mediaUri", t.mediaUri)
            })
        }
    }

    private fun decodeTracks(array: JSONArray?): List<Track> {
        if (array == null) return emptyList()
        return (0 until array.length()).mapNotNull { i ->
            val obj = array.optJSONObject(i) ?: return@mapNotNull null
            val vid = obj.optString("videoId")
            if (vid.isBlank()) return@mapNotNull null
            Track(
                videoId = vid,
                title = obj.optString("title"),
                artist = obj.optString("artist"),
                album = obj.optString("album"),
                durationSec = obj.optInt("durationSec", 0),
                coverUrl = obj.optString("coverUrl"),
                isCachedOffline = obj.optBoolean("isCachedOffline", false),
                mediaUri = obj.optString("mediaUri")
            )
        }
    }

    companion object {
        private const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        private const val KEY_ALIAS = "aurawave_vault_aes256_gcm_v1"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val FORMAT_VERSION: Byte = 1
        private const val IV_BYTES = 12
        private const val TAG_BITS = 128
        private val AAD = "aurawave_vault_v1".toByteArray(Charsets.UTF_8)

        fun getOrCreateAndroidKeyStoreKey(): SecretKey {
            val ks = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
            (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
            gen.init(
                KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
                )
                    .setKeySize(256)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setRandomizedEncryptionRequired(true)
                    .build()
            )
            return gen.generateKey()
        }
    }
}
