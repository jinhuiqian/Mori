package dev.mori

import androidx.compose.foundation.border
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalView
import android.view.HapticFeedbackConstants
import java.time.LocalDate
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.isActive
import kotlin.math.roundToInt

/** The order register contains parent IDs exactly once. A check is part of
 * its parent's drop area, even when that parent has scrolled out of view. */
internal class TaskGroups(private val entries:List<TodayTodo.Entry>,hideDone:Boolean=false,
                          private val expanded:Map<String,Boolean> = emptyMap()){
    private val all=entries.filter{it.depth==0}
    private val visible=if(hideDone) IntArray(all.size){if(all[it].done)0 else 1} else null
    fun open(row:TodayTodo.Entry)=expanded[row.id]?: (row.checksTotal==0||!row.done&&!row.skipped)
    val rows=if(!hideDone&&expanded.isEmpty()&&all.all(::open))entries else buildList {
        var children=false
        for(row in entries){
            if(row.depth==0){
                val show=!hideDone||!row.done
                if(show)add(row)
                children=show&&open(row)
            }else if(children)add(row)
        }
    }
    val parents=rows.indices.filter{rows[it].depth==0}
    private val groups=IntArray(rows.size)
    init{
        var group=-1
        for(i in rows.indices){
            if(rows[i].depth==0)group++
            groups[i]=group
        }
    }
    fun group(i:Int)=groups.getOrNull(i)?:-1
    // Anchor a scrolled page by the entry key (including individual checks).
    // If the first row disappears, bring the next incomplete parent to the top.
    fun anchorAfterFilter(index:Int,offset:Int):Pair<Int,Int> {
        if(index==0&&offset==0)return 0 to 0
        val row=rows.getOrNull(index)?:return 0 to 0
        val after=TaskGroups(entries,visible==null,expanded).rows
        val same=after.indexOfFirst{it.key==row.key}
        if(same>=0)return same to offset
        val next=rows.asSequence().drop(index+1).firstOrNull{it.depth==0&&!it.done}
        val to=if(next==null)after.lastIndex else after.indexOfFirst{it.key==next.key}
        return to.coerceAtLeast(0) to 0
    }
    fun dropGroup(hit:Int?,dragging:Boolean,lastVisible:Int?,pastLast:Boolean):Int =
        when {
            hit!=null -> group(hit)
            dragging&&pastLast&&lastVisible==rows.lastIndex -> group(rows.lastIndex)
            else -> -1
        }
    fun move(from:Int,to:Int):List<String>?{
        val order=MoriEditor.order(all.size,from,to,visible)?:return null
        return order.map{all[it].id}
    }
}

internal fun taskEdgeSpeed(y:Float,height:Float,edge:Float,back:Boolean,forward:Boolean):Float{
    if(height<=0f || edge<=0f || y<0f || y>=height)return 0f
    val zone=edge.coerceAtMost(height/3f)
    val depth=when{
        back && y<zone->y-zone
        forward && y>height-zone->y-height+zone
        else->return 0f
    }
    // Ease into the edge. Near the rim retain the existing maximum speed.
    return 14f*depth*kotlin.math.abs(depth)/zone
}

private class DragState {
    var source by mutableIntStateOf(-1)
    var target by mutableIntStateOf(-1)
    var point by mutableStateOf(Offset.Zero)
    fun reset(){source=-1;target=-1;point=Offset.Zero}
    fun update(at:Offset,groups:TaskGroups,state:LazyListState){
        point=at
        val bounds=state.layoutInfo
        val y=at.y+bounds.viewportStartOffset
        target=if(at.x<0||at.x>=bounds.viewportSize.width||at.y<0||at.y>=bounds.viewportSize.height)-1
            else {
            val items=bounds.visibleItemsInfo
            val last=items.lastOrNull()
            groups.dropGroup(items.firstOrNull{y>=it.offset&&y<it.offset+it.size}?.index,
                source>=0,last?.index,last!=null&&y>=last.offset+last.size)
        }
    }
    fun speed(state:LazyListState,edge:Float):Float{
        val size=state.layoutInfo.viewportSize
        if(source<0||point.x<0||point.x>=size.width)return 0f
        return taskEdgeSpeed(point.y,size.height.toFloat(),edge,state.canScrollBackward,state.canScrollForward)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable internal fun TaskList(
    modifier:Modifier, list:LazyListState, groups:TaskGroups, enabled:Boolean,
    dates:TaskDateDrop, canDate:(TodayTodo.Entry)->Boolean,
    onDate:(TodayTodo.Entry,LocalDate)->Unit,
    onMove:(List<String>)->Unit, content:@Composable (Int,TodayTodo.Entry)->Unit
){
    val move=rememberUpdatedState(onMove)
    val reschedule=rememberUpdatedState(onDate)
    val eligible=rememberUpdatedState(canDate)
    val active=enabled && groups.parents.size in 2..1000
    val drag=remember(groups,enabled){DragState()}
    val view=LocalView.current
    DisposableEffect(drag,dates){onDispose{dates.reset()}}
    val edge=with(LocalDensity.current){24.dp.toPx()}
    val accent=MaterialTheme.colorScheme.primary
    fun submit(from:Int,to:Int){
        if(active)groups.move(from,to)?.let{move.value(it)}
    }
    if(drag.source>=0)LaunchedEffect(drag,list,edge){
        // Keep one frame clock running across finger jitter. Restarting on
        // every speed update can starve the first scroll frame entirely.
        snapshotFlow{!dates.opened&&drag.speed(list,edge)!=0f}.collectLatest{scrolling->
            if(scrolling){
                var last=withFrameNanos{it}
                while(isActive&&drag.source>=0){
                    val now=withFrameNanos{it}
                    val speed=drag.speed(list,edge)
                    if(dates.opened||speed==0f)break
                    val delta=speed*((now-last)/1_000_000_000f).coerceIn(0f,.05f)
                    last=now
                    if(delta==0f)continue
                    if(list.scrollBy(delta)==0f)break
                    drag.update(drag.point,groups,list)
                }
            }
        }
    }
    val touch=if(!enabled)Modifier else Modifier.pointerInput(drag,list,dates){
        awaitEachGesture{
            // Let the list scroll normally until long press wins. After that,
            // take each move in the initial pass. Otherwise the LazyColumn can
            // steal a large first delta and silently discard the entire drag.
            val down=awaitFirstDown(requireUnconsumed=false)
            val held=awaitLongPressOrCancellation(down.id)?:return@awaitEachGesture
            drag.update(held.position,groups,list)
            val parent=groups.parents.getOrNull(drag.target)?:return@awaitEachGesture
            val row=groups.rows[parent]
            if(eligible.value(row))dates.start()
            if(!active&&!dates.active)return@awaitEachGesture
            drag.source=drag.target
            dates.move(held.position)
            view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            try{
                while(true){
                    val changes=awaitPointerEvent(PointerEventPass.Initial).changes
                    val event=changes.firstOrNull{it.id==held.id}?:break
                    if(event.isConsumed||changes.any{it.id!=held.id&&it.pressed})break
                    val released=event.changedToUp()
                    if(!event.pressed&&!released)break
                    event.consume()
                    if(!dates.opened)drag.update(event.position,groups,list)
                    dates.move(event.position)
                    if(!released)continue
                    val date=dates.destination
                    if(date!=null){
                        if(eligible.value(row))reschedule.value(row,date)
                    }else if(!dates.opened&&drag.target>=0&&drag.target!=drag.source)submit(drag.source,drag.target)
                    break
                }
            }finally{
                dates.reset()
                drag.reset()
            }
        }
    }
    Box(modifier.fillMaxWidth().onGloballyPositioned{dates.listOrigin=it.localToScreen(Offset.Zero)}.then(touch)){
        LazyColumn(Modifier.fillMaxSize(),state=list,contentPadding=PaddingValues(bottom=10.dp)){
            itemsIndexed(groups.rows,key={_,row->row.key}){i,row->
                val parent=groups.group(i)
                val first=row.depth==0
                val last=groups.group(i+1)!=parent
                val access=if(!active||!first)Modifier else Modifier.semantics{
                    customActions=buildList{
                        if(parent>0)add(CustomAccessibilityAction("上移待办"){submit(parent,parent-1);true})
                        if(parent<groups.parents.lastIndex)add(CustomAccessibilityAction("下移待办"){submit(parent,parent+1);true})
                    }
                }
                val rowLayer=if(parent==drag.source&&parent>=0)access.graphicsLayer{alpha=.28f} else access
                Box(if(drag.source<0)listPlacement(rowLayer) else rowLayer.drawWithContent{
                    drawContent()
                    if(!dates.opened && parent==drag.target && drag.source>=0 && drag.source!=parent){
                        val down=drag.source<parent
                        if(if(down)last else first){
                            val y=if(down)size.height-1.dp.toPx() else 1.dp.toPx()
                            drawLine(accent,Offset(6.dp.toPx(),y),Offset(size.width-6.dp.toPx(),y),2.dp.toPx())
                        }
                    }
                }){content(i,row)}
            }
        }
        val from=groups.parents.getOrNull(drag.source)
        if(from!=null&&!dates.opened&&dates.destination==null){
            val shape=RoundedCornerShape(11.dp)
            Surface(modifier=Modifier.clearAndSetSemantics{}.offset{
                val viewport=list.layoutInfo.viewportSize
                val pt=drag.point
                IntOffset((pt.x-90.dp.toPx()).roundToInt().coerceIn(0,(viewport.width-254.dp.roundToPx()).coerceAtLeast(0)),
                    (pt.y-78.dp.toPx()).roundToInt().coerceIn(0,(viewport.height-64.dp.roundToPx()).coerceAtLeast(0)))
            }.widthIn(max=254.dp).border(1.dp,accent.copy(alpha=.42f),shape),shape=shape,shadowElevation=4.dp){
                Row(Modifier.padding(horizontal=11.dp,vertical=8.dp),
                    verticalAlignment=androidx.compose.ui.Alignment.CenterVertically){
                    WorkspaceMark(Mark.Grip,Modifier.size(15.dp),accent)
                    Spacer(Modifier.width(6.dp))
                    Text(groups.rows[from].text.ifBlank{"图片待办"},fontSize=14.sp,
                        fontWeight=androidx.compose.ui.text.font.FontWeight.Medium,
                        maxLines=2,overflow=TextOverflow.Ellipsis)
                }
            }
        }
    }
}
