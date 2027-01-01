package dev.mori

import android.graphics.Paint
import android.graphics.Typeface
import androidx.compose.foundation.layout.Spacer
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.res.ResourcesCompat
import java.util.Locale
import kotlin.math.roundToInt

// Match the folded sheet and badge on the desktop. These are icon labels,
// independent of text scaling. The accessible name remains the file name.
internal enum class DocumentMark(val label: String, val tone: Color) {
    Document("W", Color(0xff396cdf)),
    Table("X", Color(0xff078956)),
    Slides("P", Color(0xffdc6233)),
    Pdf("PDF", Color(0xffdf454b)),
    Archive("ZIP", Color(0xffb67920)),
    Article("TXT", Color(0xff61779b)),
    Markdown("MD", Color(0xff61779b)),
    Code("</>", Color(0xff6057be)),
    Image("IMG", Color(0xff277e91)),
    Movie("VID", Color(0xff5263bf)),
    Audio("♪", Color(0xff17746c)),
    App("APP", Color(0xff475f75)),
    File("", Color(0xff627795));

    companion object {
        fun forName(name: String): DocumentMark = when (name.substringAfterLast('.', "").lowercase(Locale.ROOT)) {
            "doc", "docx", "rtf", "wps" -> Document
            "xls", "xlsx", "xlsm", "csv", "tsv", "et" -> Table
            "ppt", "pptx", "dps", "key" -> Slides
            "pdf" -> Pdf
            "zip", "rar", "7z", "tar", "gz", "iso" -> Archive
            "txt", "log", "ini" -> Article
            "md", "markdown" -> Markdown
            "cs", "dart", "ts", "tsx", "js", "py", "json", "yaml", "yml", "xml", "sql", "ps1", "sh", "cmd", "bat",
            "html", "cpp", "rs", "kt", "java" -> Code
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "ico", "heic", "heif", "avif" -> Image
            "mp4", "mkv", "mov", "avi", "wmv", "webm", "flv", "3gp", "m4v" -> Movie
            "mp3", "wav", "flac", "aac", "m4a", "ogg", "opus" -> Audio
            "exe", "msi", "msix", "appx", "apk" -> App
            else -> File
        }
    }
}

@Composable internal fun FileMark(name: String, modifier: Modifier = Modifier) {
    val type = remember(name) { DocumentMark.forName(name) }
    val context = LocalContext.current
    val face = remember(context) { ResourcesCompat.getFont(context, R.font.mori_geist_semibold) ?: Typeface.DEFAULT_BOLD }
    val dark = MaterialTheme.colorScheme.background.luminance() < .25f
    Spacer(modifier.drawWithCache {
        val unit = size.minDimension / 32f
        if (unit <= 0f) return@drawWithCache onDrawBehind {}
        val dx = (size.width - 32f * unit) / 2f
        val dy = (size.height - 32f * unit) / 2f
        fun x(n: Int) = (dx + n * unit).roundToInt().toFloat()
        fun y(n: Int) = (dy + n * unit).roundToInt().toFloat()
        val sheet = Path().apply {
            moveTo(x(8), y(1)); lineTo(x(20), y(1)); lineTo(x(28), y(9)); lineTo(x(28), y(28))
            quadraticTo(x(28), y(31), x(25), y(31)); lineTo(x(8), y(31))
            quadraticTo(x(5), y(31), x(5), y(28)); lineTo(x(5), y(4))
            quadraticTo(x(5), y(1), x(8), y(1)); close()
        }
        val fold = Path().apply {
            moveTo(x(20), y(1)); lineTo(x(28), y(9)); lineTo(x(22), y(9))
            quadraticTo(x(20), y(9), x(20), y(7)); close()
        }
        val base = type.tone
        val paper = lerp(base, Color.White, if (dark) .25f else .10f)
        val page = Brush.verticalGradient(listOf(
            paper.copy(alpha = if (dark) .40f else .13f),
            paper.copy(alpha = if (dark) .30f else .19f)
        ), y(1), y(31))
        val corner = paper.copy(alpha = if (dark) .85f else .55f)
        val short = type.label.length == 1
        val origin = Offset(x(2), y(if (short) 11 else 12))
        val labelSize = Size(x(if (short) 18 else 25) - origin.x, y(if (short) 27 else 26) - origin.y)
        val badge = Brush.verticalGradient(listOf(lerp(base, Color.White, .12f), base,
            lerp(base, Color.Black, .1f)), origin.y, origin.y + labelSize.height)
        val radius = CornerRadius(unit * 3.2f)
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG).apply {
            typeface = face
            textSize = (if (short) 11f else 8.1f) * unit
            color = android.graphics.Color.WHITE
            textAlign = Paint.Align.CENTER
            val measured = measureText(type.label)
            if (measured > labelSize.width * .88f) textSize *= labelSize.width * .88f / measured
        }
        val bounds = android.graphics.Rect()
        paint.getTextBounds(type.label, 0, type.label.length, bounds)
        val baseline = (origin.y + labelSize.height / 2f - bounds.exactCenterY()).roundToInt().toFloat()
        val middle = origin.x + labelSize.width / 2f
        onDrawBehind {
            drawPath(sheet, page)
            drawPath(fold, corner)
            if (type.label.isNotEmpty()) {
                drawRoundRect(badge, origin, labelSize, radius)
                drawContext.canvas.nativeCanvas.drawText(type.label, middle, baseline, paint)
            } else {
                for (i in 0..2) {
                    drawRoundRect(base, Offset(x(9), y(14 + i*4)), Size(unit * (if(i==2) 8f else 15f),
                        1.7f*unit), CornerRadius(.85f*unit))
                }
            }
        }
    })
}
