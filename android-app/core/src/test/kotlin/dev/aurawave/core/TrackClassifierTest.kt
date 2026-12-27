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

    @Test
    fun blocksDottedAiTagsAndSymbolBrackets() {
        assertFalse(TrackClassifier.isOriginalCandidate("Em Gì Ơi (A.I. Cover)", "Channel X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Nơi Này Có Anh [A.I.]", "Some Channel"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bài Ca Hay - A.I", "Channel"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bài Ca (AI✓)", "Channel"))
        assertFalse(TrackClassifier.isOriginalCandidate("Song (A. I. Version)", "Channel"))
    }

    @Test
    fun blocksNewGenerationToolsAndVietnameseAiPhrases() {
        assertFalse(TrackClassifier.isOriginalCandidate("Chill Song (MusicGen)", "Studio"))
        assertFalse(TrackClassifier.isOriginalCandidate("Beat Stable Audio Demo", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Song (Jammable Cover)", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Song (Voicify AI)", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("DiffSinger Test Track", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Synthesizer V Demo", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Giọng Ca AI - Em Đã Quên Anh", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bài Hát Làm Bằng AI", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Hát Lại Bằng AI - Nơi Này Có Anh", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Nhạc Viết Bằng AI 2026", "X"))
    }

    @Test
    fun blocksNewRemixVariantsButKeepsLegitTitles() {
        assertFalse(TrackClassifier.isOriginalCandidate("Song (SpedUp)", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Song Daycore", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Song TikTok Version", "X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Việt Mix 2026", "DJ X"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bay Phòng Cực Căng", "DJ X"))

        // Pronoun "ai", "mãi", and dotted initials must not be flagged.
        assertTrue(TrackClassifier.isOriginalCandidate("Ai Là Người Ta", "Hà Anh Tuấn", "Single", 245))
        assertTrue(TrackClassifier.isOriginalCandidate("Mãi Yêu Em", "Ca Sĩ A", "Single", 200))
        assertTrue(TrackClassifier.isOriginalCandidate("Ai Đợi Mình Được Mãi", "Thanh Hưng", "Single", 260))
        assertTrue(TrackClassifier.isOriginalCandidate("Bài Ca Mùa Hè", "M. A. Ivan", "Single", 210))
        assertTrue(TrackClassifier.isOriginalCandidate("Ai Đưa Em Về", "Ca Sĩ B", "Single", 230))
    }
}
