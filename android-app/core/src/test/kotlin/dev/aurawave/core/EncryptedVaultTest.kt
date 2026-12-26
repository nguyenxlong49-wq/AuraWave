package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.File
import javax.crypto.AEADBadTagException
import javax.crypto.KeyGenerator

class EncryptedVaultTest {
    private fun testKey() = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()

    @Test
    fun encryptsAndRestoresFavoritesWithoutPlaintextLeak() {
        val dir = createTempDir("aw-vault-test")
        try {
            val file = File(dir, "vault.enc")
            val key = testKey()
            val vault = EncryptedVault(file) { key }
            val sample = Track("v1", "Đưa Nhau Đi Trốn", "Đen Vâu", "", 193, "", true, "file:///a.m4a")
            vault.save(VaultSummary(favorites = listOf(sample), recent = listOf(sample)))

            val raw = file.readText(Charsets.ISO_8859_1)
            assertFalse("Plaintext title must not leak in vault file", raw.contains("Đưa Nhau Đi Trốn"))
            assertFalse("Plaintext artist must not leak in vault file", raw.contains("Đen Vâu"))

            val restored = vault.load()
            assertEquals(1, restored.favorites.size)
            assertEquals("Đưa Nhau Đi Trốn", restored.favorites.first().title)
            assertEquals(1, restored.recent.size)
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun rejectsTamperedCiphertext() {
        val dir = createTempDir("aw-vault-tamper")
        try {
            val file = File(dir, "vault.enc")
            val key = testKey()
            val vault = EncryptedVault(file) { key }
            vault.save(VaultSummary(favorites = listOf(Track("v2", "Kẻ Say Tình", "Quốc Thiên", "", 240, "", false, ""))))
            val bytes = file.readBytes()
            bytes[bytes.lastIndex] = (bytes[bytes.lastIndex].toInt() xor 0xFF).toByte()
            file.writeBytes(bytes)

            assertThrows(AEADBadTagException::class.java) { vault.load() }
        } finally {
            dir.deleteRecursively()
        }
    }
}
