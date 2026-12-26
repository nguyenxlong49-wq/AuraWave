package dev.aurawave.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class VerifiedMusicRegistryTest {
    @Test
    fun recognizesVerifiedVietnameseAndGlobalArtistsAndLabels() {
        assertTrue(VerifiedMusicRegistry.isVerified("Sơn Tùng M-TP", "Single"))
        assertTrue(VerifiedMusicRegistry.isVerified("Đen Vâu, Min", "Single"))
        assertTrue(VerifiedMusicRegistry.isVerified("Taylor Swift", "Midnights"))
        assertTrue(VerifiedMusicRegistry.isVerified("NewJeans", "ADOR"))
        assertTrue(VerifiedMusicRegistry.isVerified("Nghệ sĩ mới", "SpaceSpeakers Label"))
        assertTrue(VerifiedMusicRegistry.isVerified("Nghệ sĩ mới", "Universal Music Vietnam"))
    }

    @Test
    fun blocksSuspiciousUnverifiedAiFarmChannels() {
        assertFalse(VerifiedMusicRegistry.isVerified("Relaxing Music Studio", "No Copyright"))
        assertTrue(VerifiedMusicRegistry.isSuspiciousUnverifiedChannel("Relaxing Music Studio", "No Copyright"))
        assertFalse(TrackClassifier.isOriginalCandidate("Mưa Đêm", "Chill Vibes", "No Copyright"))
        assertTrue(TrackClassifier.isOriginalCandidate("Nơi Này Có Anh", "Sơn Tùng M-TP", "Single", 260))
    }
}
