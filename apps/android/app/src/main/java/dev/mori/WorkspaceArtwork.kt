package dev.mori

import android.graphics.Bitmap
import android.util.LruCache
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.imageResource

/** One cache per mounted sheet. Alpha and tint remain draw-time properties. */
internal class WorkspaceArtwork(private val source: ImageBitmap, private val side: Int) {
    private val columns = source.width / side
    private val tiles = object : LruCache<Int, ImageBitmap>(160 * 1024) {
        override fun sizeOf(key: Int, value: ImageBitmap) = value.width * value.height * 4
    }

    fun tile(index: Int, pixels: Int): ImageBitmap {
        val edge = pixels.coerceIn(1, side)
        val key = index * (side + 1) + edge
        tiles.get(key)?.let { return it }
        val raw = IntArray(side * side)
        source.readPixels(raw, (index % columns) * side, (index / columns) * side, side, side)
        val filtered = reduceArtwork(raw, side, edge)
        val result = Bitmap.createBitmap(filtered, edge, edge, Bitmap.Config.ARGB_8888).asImageBitmap()
        tiles.put(key, result)
        return result
    }
}

@Composable internal fun rememberArtwork(resource: Int, side: Int): WorkspaceArtwork {
    val sheet = ImageBitmap.imageResource(resource)
    return remember(sheet, side) { WorkspaceArtwork(sheet, side) }
}

// Android's source colors are straight ARGB. Integrate the source rectangle
// in premultiplied space to keep white edges clean on dark surfaces. Only
// 72 and 96px tiles enter here; even 255 * 255 * 96² fits in an Int.
internal fun reduceArtwork(raw: IntArray, side: Int, edge: Int): IntArray {
    require(side in 1..96 && raw.size == side * side && edge in 1..side)
    if (side == edge) return raw
    val area = side * side
    val out = IntArray(edge * edge)
    for (y in 0 until edge) {
        val top = y * side
        val bottom = top + side
        for (x in 0 until edge) {
            val left = x * side
            val right = left + side
            var a = 0
            var r = 0
            var g = 0
            var b = 0
            for (sy in top / edge..(bottom - 1) / edge) {
                val dy = minOf(bottom, (sy + 1) * edge) - maxOf(top, sy * edge)
                for (sx in left / edge..(right - 1) / edge) {
                    val color = raw[sy * side + sx]
                    val dx = minOf(right, (sx + 1) * edge) - maxOf(left, sx * edge)
                    val weight = (color ushr 24) * dx * dy
                    a += weight
                    r += (color ushr 16 and 255) * weight
                    g += (color ushr 8 and 255) * weight
                    b += (color and 255) * weight
                }
            }
            val alpha = (a + area / 2) / area
            if (alpha != 0) {
                val half = a / 2
                out[y * edge + x] = (alpha shl 24) or (((r + half) / a) shl 16) or
                    (((g + half) / a) shl 8) or ((b + half) / a)
            }
        }
    }
    return out
}
