package dev.aurawave.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TrackClassifierTest {
    @Test
    fun rejectsAiMedleysAndRemixesWhileKeepingLegitOriginals() {
        // Medleys & Liên khúc
        assertFalse(TrackClassifier.isOriginalCandidate("Liên Khúc Mùa Hè"))
        assertFalse(TrackClassifier.isOriginalCandidate("LK Nhạc Trẻ Hay Nhất 2026"))
        assertFalse(TrackClassifier.isOriginalCandidate("Nonstop Việt Mix 2026"))
        assertFalse(TrackClassifier.isOriginalCandidate("Tuyển Tập Nhạc Buồn", "V-Pop", "", durationSec = 1800))

        // Remixes & Vinahouse & DJ
        assertFalse(TrackClassifier.isOriginalCandidate("Nơi Này Có Anh Remix"))
        assertFalse(TrackClassifier.isOriginalCandidate("Cắt Đôi Nỗi Sầu Vinahouse", "DJ Thái Hoàng"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bên Trên Tầng Lầu (Sped Up)"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bài Hát Hay", "DJ Mix Official"))

        // AI music & AI covers ("nhạc AI" & "bìa AI")
        assertFalse(TrackClassifier.isOriginalCandidate("Bài hát (AI Cover)"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bìa AI - Em Của Ngày Hôm Qua"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bìa Bài Hát AI: Nơi Này Có Anh"))
        assertFalse(TrackClassifier.isOriginalCandidate("Đêm Mưa [Suno AI]"))
        assertFalse(TrackClassifier.isOriginalCandidate("Mùa Đông Không Lạnh", "Ca Sĩ AI Official"))
        assertFalse(TrackClassifier.isOriginalCandidate("Nhạc AI Buồn 2026"))
        assertFalse(TrackClassifier.isOriginalCandidate("Hát Hay - AI"))

        // Legitimate original Vietnamese songs (including pronoun "Ai")
        assertTrue(TrackClassifier.isOriginalCandidate("Ai Là Người Ta (Official MV)", "Hà Anh Tuấn", "Single", 245))
        assertTrue(TrackClassifier.isOriginalCandidate("Ai Chung Tình Được Mãi", "Đinh Tùng Huy", "Single", 310))
        assertTrue(TrackClassifier.isOriginalCandidate("Chúng Ta Của Tương Lai", "Sơn Tùng M-TP", "Single", 250))
    }
}
