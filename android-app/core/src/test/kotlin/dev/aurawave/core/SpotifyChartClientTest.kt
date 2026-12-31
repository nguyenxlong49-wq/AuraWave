package dev.aurawave.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SpotifyChartClientTest {
    @Test
    fun parsesKworbUtf8DailyStreamsAndMergesEmbedDuration() {
        val kworbHtml = """
            <html><body><table><tbody>
            <tr><td class="np">1</td>
            <td class="np">+2</td>
            <td class="text mp"><div><a href="../artist/7kBsX15IDun9YxuVmKCMYJ.html">Hngle</a> - <a href="../track/6ELX356o21U28T73ZxruUj.html">Tìm Em</a> (w/ <a href="../artist/4fCHhderLwLacsIOIKgu3J.html">Bảo Anh</a>)</div></td>
            <td>193</td><td>1</td><td>(x86)</td>
            <td>160,786</td><td>-3,240</td>
            <td>1,153,677</td><td>+1,583</td>
            <td>35,104,351</td></tr>
            </tbody></table></body></html>
        """.trimIndent()

        val kworb = SpotifyChartClient.parseKworbDailyHtml(kworbHtml, 100)
        assertEquals(1, kworb.size)
        assertEquals(1, kworb[0].rank)
        assertEquals("+2", kworb[0].rankChange)
        assertEquals("6ELX356o21U28T73ZxruUj", kworb[0].spotifyTrackId)
        assertEquals("Tìm Em", kworb[0].title)
        assertEquals("Hngle, Bảo Anh", kworb[0].artist)
        assertEquals(160_786L, kworb[0].dailyStreams)
        assertEquals(35_104_351L, kworb[0].totalStreams)

        val virtId = SpotifyChartClient.virtualChartVideoId(kworb[0])
        assertEquals(11, virtId.length)
        assertTrue(virtId.startsWith("sp_"))

        val embedHtml = """<!DOCTYPE html><html><body><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"trackList":[{"uri":"spotify:track:6ELX356o21U28T73ZxruUj","title":"Tìm Em (feat. Bảo Anh)","subtitle":"Hngle,\u00a0Bảo Anh","duration":274589}]}}}}}}</script></body></html>"""
        val embed = SpotifyChartClient.parseSpotifyEmbedHtml(embedHtml, 100)
        assertEquals(1, embed.size)
        assertEquals(274, embed[0].durationSec)

        val merged = SpotifyChartClient.mergeKworbAndEmbed(kworb, embed)
        assertEquals(274, merged[0].durationSec)
        assertEquals(160_786L, merged[0].dailyStreams)
    }

    @Test
    fun pickBestMatchPrefersDurationMatchedOriginalOverRemix() {
        val entry = RawSpotifyEntry(
            rank = 1,
            rankChange = "=",
            spotifyTrackId = "6ELX356o21U28T73ZxruUj",
            title = "Tìm Em",
            artist = "Hngle, Bảo Anh",
            primaryArtist = "Hngle",
            durationSec = 274,
            dailyStreams = 160_786L
        )
        val remix = Track("11111111111", "Tìm Em (Vinahouse Remix)", "DJ Mix", "", 205, "", false, "", false)
        val original = Track("22222222222", "Tìm Em (feat. Bảo Anh)", "Hngle", "Single", 275, "", false, "", true)

        val best = SpotifyChartClient.pickBestMatch(entry, listOf(remix, original))
        assertNotNull(best)
        assertEquals("22222222222", best?.videoId)
    }
}
