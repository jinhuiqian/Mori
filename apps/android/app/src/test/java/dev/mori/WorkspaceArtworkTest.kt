package dev.mori

import org.junit.Assert.*
import org.junit.Test

class WorkspaceArtworkTest {
    @Test fun transparentNeighborsDoNotTintWhiteHairlines() {
        for (size in listOf(72, 96)) {
            val src = IntArray(size * size) { 0x0000ff00 }
            for (row in 0 until size) src[row * size + size / 2] = 0xffffffff.toInt()
            for (edge in listOf(18, 23, 37, 55, 63)) {
                val scaled = reduceArtwork(src, size, edge)
                for (row in 0 until edge) {
                    var alpha = 0
                    for (col in 0 until edge) {
                        val color = scaled[row * edge + col]
                        if (color != 0) assertEquals(0xffffff, color and 0xffffff)
                        alpha += color ushr 24
                    }
                    assertEquals(255.0 * edge / size, alpha.toDouble(), 1.0)
                }
            }
        }
    }

    @Test fun fullSizeReusesInputAndOpaqueTintsAreStable() {
        val blue = 0xff2767df.toInt()
        val art = IntArray(96 * 96) { blue }
        assertSame(art, reduceArtwork(art, 96, 96))
        for (edge in listOf(1, 21, 48, 61, 95)) {
            assertTrue(reduceArtwork(art, 96, edge).all { it == blue })
        }
    }
}
