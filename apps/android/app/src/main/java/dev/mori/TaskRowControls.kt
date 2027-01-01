package dev.mori

import android.view.HapticFeedbackConstants
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.platform.ViewConfiguration
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import kotlin.math.round

/** The ring and tick share the same centre. Pulse only the drawing, never
 * the hit area. A recycled row starts at its current value without a pulse. */
@Composable internal fun TaskCompletion(row:TodayTodo.Entry,width:Dp,enabled:Boolean,toggle:()->Unit){
    val colors=MaterialTheme.colorScheme
    val feedback=LocalView.current
    val title=row.text.substringBefore('\n').take(120).ifBlank{"待办"}
    val active=row.canToggle&&enabled
    val action=if(!row.canToggle)Modifier else Modifier.toggleable(row.done,enabled=active,role=Role.Checkbox){
        feedback.performHapticFeedback(if(it)HapticFeedbackConstants.VIRTUAL_KEY else HapticFeedbackConstants.CLOCK_TICK)
        toggle()
    }
    Box(Modifier.size(width,48.dp).then(action).semantics{
        contentDescription=when{
            row.canToggle->title
            row.checksTotal>0->if(row.done)"检查已完成"else"逐项检查后自动完成"
            else->if(row.done)"已完成"else"未完成"
        }
    },contentAlignment=Alignment.Center){
        if(!row.canToggle&&row.checksTotal>0){
            if(row.done)WorkspaceMark(Mark.Checked,Modifier.size(21.dp),colors.onSurfaceVariant)
            else WorkspaceMark(Mark.Multi,Modifier.size(21.dp),colors.onSurfaceVariant)
            return@Box
        }
        val target=if(row.done)1f else 0f
        val progress=rowMotion(target,if(row.done)220 else 0)
        val tick=rowMotion(target,200,FastOutSlowInEasing)
        val accent=colors.primaryContainer
        val outline=if(active)androidx.compose.ui.graphics.lerp(colors.surface,colors.onSurfaceVariant,.75f)
            else colors.onSurfaceVariant.copy(alpha=.28f)
        Canvas(Modifier.size(36.dp)){
            val p=progress?.value?:target
            val alpha=if(p>0f)(1f-p)*.45f else 0f
            if(alpha>.01f)scale(.72f+p*.72f){
                drawCircle(accent.copy(alpha=alpha),10.25.dp.toPx(),style=Stroke(1.5.dp.toPx()))
            }
            scale(1f+.64f*p*(1f-p)){
                val extent=18.dp.roundToPx().toFloat()
                val width=1.5.dp.toPx()
                val r=6.5.dp.toPx()
                val origin=Offset(round(center.x-extent/2),round(center.y-extent/2))
                val t=tick?.value?:target
                if(t<.5f){
                    drawRoundRect(outline,origin+Offset(width/2,width/2),Size(extent-width,extent-width),
                        CornerRadius(r-width/2),style=Stroke(width))
                }
                if(t>0f){
                    drawRoundRect(accent.copy(alpha=(2*t).coerceAtMost(1f)),origin,
                        Size(extent,extent),CornerRadius(r))
                    val checked=(2*t-1f).coerceIn(0f,1f)
                    if(checked>0f){
                        val a=origin+Offset(.15f*extent,.45f*extent)
                        val b=origin+Offset(.4f*extent,.7f*extent)
                        val c=origin+Offset(.85f*extent,.25f*extent)
                        val stroke=2.dp.toPx()
                        drawLine(colors.onPrimaryContainer,a,a+(b-a)*(checked*2).coerceAtMost(1f),stroke,StrokeCap.Round)
                        if(checked>.5f)drawLine(colors.onPrimaryContainer,b,b+(c-b)*(2*checked-1),stroke,StrokeCap.Round)
                    }
                }
            }
        }
    }
}

@Composable internal fun TaskCheckToggle(row:TodayTodo.Entry,open:Boolean,toggle:()->Unit){
    val angle by animateFloatAsState(if(open)180f else 0f,tween(180,easing=homeCurve),label="checklist-disclosure")
    val prefix=when{
        row.skipped->"已跳过 · "
        row.done->"已完成 "
        else->"检查进度 "
    }
    TextButton(onClick=toggle,modifier=Modifier.padding(start=12.dp)
        .semantics{stateDescription=if(open)"已展开"else"已收起"}){
        WorkspaceMark(Mark.Expand,Modifier.size(18.dp).graphicsLayer{rotationZ=angle})
        Spacer(Modifier.width(8.dp))
        Text(prefix+row.checksDone+"/"+row.checksTotal,style=LocalTextStyle.current.copy(fontFeatureSettings="tnum"))
    }
}

internal enum class RowTool { Details, Copy, Attach, Schedule, Delete }

/** Keep the menu within the space before the drag handle. Expanding a
 * 38dp target into the adjacent 20dp grip causes taps to win over sorting. */
@Composable internal fun PreciseTouch(width:Dp,height:Dp,content:@Composable ()->Unit){
    val source=LocalViewConfiguration.current
    val bounded=remember(source,width,height){object:ViewConfiguration by source{
        override val minimumTouchTargetSize=DpSize(width,height)
    }}
    CompositionLocalProvider(LocalViewConfiguration provides bounded,content=content)
}

@Composable internal fun TaskActionMenu(enabled:Boolean,copied:Boolean,
    hasDetails:Boolean,hasClock:Boolean,photoOnly:Boolean,run:(RowTool)->Unit){
    val colors=MaterialTheme.colorScheme
    var more by remember{mutableStateOf(false)}
    var initialized by remember{mutableStateOf(false)}
    Box {
        val target=if(copied)1f else 0f
        val scale=rowMotion(target,180)?.value?:target
        val success=taskSuccessColor()
        PreciseTouch(38.dp,48.dp){
        Box(Modifier.size(38.dp,48.dp).clip(RoundedCornerShape(10.dp))
            .clickable(enabled=enabled,role=Role.Button){initialized=true;more=true}
            .semantics{
                contentDescription=if(copied)"已复制"else"事项操作"
                if(copied)liveRegion=LiveRegionMode.Polite
            },contentAlignment=Alignment.Center){
            // Keep both vector viewports fixed instead of remeasuring the
            // row and re-rasterizing fractional icon sizes during feedback.
            fun icon(factor:Float)=Modifier.size(19.dp).then(if(factor==1f)Modifier else
                Modifier.graphicsLayer{alpha=factor;scaleX=factor;scaleY=factor})
            if(scale<1f)MoriGlyph("more",icon(1f-scale),colors.onSurfaceVariant)
            if(scale>0f)MoriGlyph("check",icon(scale),success)
        }
        }
        if(initialized)DropdownMenu(expanded=more&&enabled,onDismissRequest={more=false},modifier=Modifier.widthIn(min=208.dp,max=280.dp),
            offset=DpOffset(0.dp,(-8).dp),shape=RoundedCornerShape(12.dp),containerColor=colors.surface,
            border=BorderStroke(1.dp,colors.outlineVariant.copy(alpha=.72f)),shadowElevation=6.dp){
            @Composable fun item(action:RowTool,title:String,mark:Mark){
                val ink=if(action==RowTool.Delete)colors.error else colors.onSurface
                Row(Modifier.fillMaxWidth().heightIn(min=48.dp).clickable(role=Role.Button){
                    more=false
                    run(action)
                }.padding(horizontal=16.dp),verticalAlignment=Alignment.CenterVertically){
                    WorkspaceMark(mark,Modifier.size(18.dp),ink)
                    Spacer(Modifier.width(12.dp))
                    Text(title,fontSize=14.sp,color=ink,fontWeight=FontWeight.Medium,maxLines=1,overflow=TextOverflow.Ellipsis)
                }
            }
            @Composable fun line(){
                Box(Modifier.fillMaxWidth().height(16.dp),contentAlignment=Alignment.Center){
                    HorizontalDivider(color=colors.outlineVariant)
                }
            }
            if(!hasDetails)item(RowTool.Details,"标签与关联人",Mark.Label)
            if(!photoOnly)item(RowTool.Copy,"复制",Mark.OutlineCopy)
            if(!hasDetails||!photoOnly)line()
            item(RowTool.Attach,"添加附件",Mark.Clip)
            if(!hasClock)item(RowTool.Schedule,"安排时间",Mark.Time)
            line()
            item(RowTool.Delete,"删除",Mark.Delete)
        }
    }
}
