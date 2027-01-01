package dev.mori

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.sp

@Composable internal fun TaskBody(row:TodayTodo.Entry,open:(String)->Unit){
    val colors=MaterialTheme.colorScheme
    val opacity=rowMotion(if(row.done).62f else 1f,180)
    val fade=when {
        opacity!=null->Modifier.graphicsLayer{alpha=opacity.value}
        row.done->Modifier.graphicsLayer{alpha=.62f}
        else->Modifier
    }
    val strike=if(row.done)TextDecoration.LineThrough else null
    val ink=if(row.done)colors.onSurfaceVariant else colors.onSurface
    if(row.formatting.isEmpty()){
        Text(row.text,fade,fontSize=16.sp,lineHeight=24.sp,textDecoration=strike,color=ink)
        return
    }
    val action=rememberUpdatedState(open)
    val label=remember(row.text,row.formatting,colors){
        buildAnnotatedString {
            append(row.text)
            for(mark in row.formatting){
                val s=mark.style
                if(s and TodoMarkup.HEADING!=0)addStyle(SpanStyle(fontWeight=FontWeight.SemiBold,fontSize=17.sp),mark.start,mark.end)
                if(s and TodoMarkup.BOLD!=0)addStyle(SpanStyle(fontWeight=FontWeight.SemiBold),mark.start,mark.end)
                if(s and TodoMarkup.QUOTE!=0)addStyle(SpanStyle(color=colors.onSurfaceVariant),mark.start,mark.end)
                if(s and (TodoMarkup.ITALIC or TodoMarkup.QUOTE)!=0)addStyle(SpanStyle(fontStyle=FontStyle.Italic),mark.start,mark.end)
                if(s and TodoMarkup.CODE!=0)addStyle(SpanStyle(fontFamily=FontFamily.Monospace,background=colors.surfaceContainerHigh),mark.start,mark.end)
                val url=mark.url?:continue
                addStyle(SpanStyle(color=colors.primary,textDecoration=TextDecoration.Underline),mark.start,mark.end)
                addLink(LinkAnnotation.Clickable("link-${mark.start}"){action.value(url)},mark.start,mark.end)
            }
        }
    }
    Text(label,fade,fontSize=16.sp,lineHeight=24.sp,textDecoration=strike,color=ink)
}
