package dev.aurawave.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class TrackClassifierTest {
    @Test fun rejectsTaggedVersionsAndMedleys() {
        assertFalse(TrackClassifier.isOriginalCandidate("Liên Khúc Mùa Hè"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bài hát (AI Cover)"))
        assertFalse(TrackClassifier.isOriginalCandidate("Bài hát (Cover)"))
        assertTrue(TrackClassifier.isOriginalCandidate("Ai Là Người Ta (Official MV)"))
    }
}
