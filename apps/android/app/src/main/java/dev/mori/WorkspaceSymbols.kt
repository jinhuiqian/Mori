package dev.mori

import androidx.compose.foundation.layout.Spacer
import androidx.compose.ui.draw.drawWithCache
import kotlin.math.roundToInt
import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize

/** The original workspace artwork, exported by tools/rust_ui/export_panel_icons_test.dart. */
internal enum class WorkspaceSymbol{
    ClipCode, ClipLink, ClipText, Library,
    Document, Table, Slides, Archive, Pdf, Article, File, Code,
    Picture, Movie, Music, Apps,
    Daylight, NextWeek, Moon, Alarm,
    Calendar, Notification, Clock, Repeating
}

internal val LocalSymbolSheet=staticCompositionLocalOf<Lazy<WorkspaceArtwork>?>{null}

@Composable internal fun WorkspaceSymbolImage(symbol:WorkspaceSymbol,modifier:Modifier,tint:Color?=null){
    val sheet=LocalSymbolSheet.current?.value?:rememberArtwork(R.drawable.workspace_symbols,72)
    Spacer(modifier.drawWithCache {
        val edge=size.minDimension.roundToInt().coerceAtLeast(1)
        val image=sheet.tile(symbol.ordinal,edge)
        val at=IntOffset(((size.width-edge)*.5f).roundToInt(),((size.height-edge)*.5f).roundToInt())
        val color=tint?.let { ColorFilter.tint(it) }
        onDrawBehind {
            drawImage(image,dstSize=IntSize(edge,edge),dstOffset=at,
                filterQuality=FilterQuality.Low,colorFilter=color)
        }
    })
}
