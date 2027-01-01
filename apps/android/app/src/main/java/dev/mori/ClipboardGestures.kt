package dev.mori

import android.os.SystemClock
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.first

internal enum class ClipSwipe { None, Copy, Remove }
internal fun clipDragAction(distance:Float,width:Int,visible:Float=distance)=when{
    width<=0 -> ClipSwipe.None
    minOf(distance,visible)>=width*.26f -> ClipSwipe.Copy
    maxOf(distance,visible)<=-width*.30f -> ClipSwipe.Remove
    else -> ClipSwipe.None
}

/** Only store the immutable identity of a removal. A later synchronized
 * version with the same id must stay visible and must never be deleted. */
internal fun HomeMemory.stageClips(items:List<ClipItem>,now:Long):Boolean {
    if(removingClips||items.isEmpty())return false
    val merged=queuedClips.associateByTo(linkedMapOf()){it.id}
    for(item in items)merged[item.id]=item.copy(preview="",swatch=-1,truncated=false)
    clipRemovalAt=now
    clipUndoSeconds=0
    clipRemovalError=""
    queuedClips=merged.values.toList()
    return true
}

internal fun List<ClipItem>.withoutPending(pending:List<ClipItem>):List<ClipItem>{
    if(pending.isEmpty())return this
    val hidden=pending.associateBy{it.id}
    return filterNot{row->
        hidden[row.id]?.let{it.at==row.at&&it.first==row.first&&it.second==row.second&&it.secret==row.secret}==true
    }
}

internal fun HomeMemory.undoClips(expected:List<ClipItem>):Boolean{
    if(removingClips || expected.isEmpty() || queuedClips!==expected)return false
    queuedClips=emptyList()
    clipUndoSeconds=0
    return true
}

// Observe the physical press without consuming it. TextButton still owns
// release, cancellation, keyboard activation and accessibility actions.
internal fun Modifier.guardUndoPress(memory:HomeMemory,queue:List<ClipItem>)=pointerInput(memory,queue){
    awaitEachGesture{
        awaitFirstDown(requireUnconsumed=false,pass=PointerEventPass.Initial)
        memory.heldUndo=queue
        try{
            while(awaitPointerEvent(PointerEventPass.Initial).changes.any{it.pressed}){ /* wait for release */ }
        }finally{
            if(memory.heldUndo===queue)memory.heldUndo=null
        }
    }
}

/** Keep the grace period across tabs, stop on owner retirement, check the
 * revision of every pending item again inside the store's write lock. */
@Composable internal fun ClipRemovalEffect(owner:HomeScope,memory:HomeMemory){
    val queue=memory.queuedClips
    val accessibility=LocalAccessibilityManager.current
    LaunchedEffect(owner,queue){
        if(queue.isEmpty())return@LaunchedEffect
        val recommended=accessibility?.calculateRecommendedTimeoutMillis(5000L,
            containsIcons=false,containsText=true,containsControls=true)?:5000L
        val due=memory.clipRemovalAt+recommended.coerceIn(5000L,60000L)
        // One wake per visible second. A late frame must never extend the
        // grace period or commit the replacement batch.
        while(memory.queuedClips===queue){
            val left=due-SystemClock.elapsedRealtime()
            if(left<=0L)break
            memory.clipUndoSeconds=((left+999)/1000).toInt()
            delay((left-1)%1000+1)
        }
        if(memory.heldUndo===queue){
            snapshotFlow{memory.heldUndo!==queue}.first{it}
            // Complete the up event before deciding whether to commit.
            withFrameNanos{}
        }
        if(memory.queuedClips!==queue)return@LaunchedEffect
        memory.removingClips=true
        try{
            if(!owner.current())return@LaunchedEffect
            attempt({memory.clipRemovalError=it}){
                owner.guarded{
                    val store=ClipboardHistory.get(owner.context,owner.peer)
                    synchronized(store){
                        queue.forEach{store.checked(it)}
                        store.update{state->queue.forEach{state.delete(it.id)}}
                    }
                }
            }
        }finally{
            if(memory.queuedClips===queue){
                memory.queuedClips=emptyList()
                memory.clipUndoSeconds=0
            }
            memory.removingClips=false
        }
    }
}

@Composable internal fun ClipGestureRow(
    item:ClipItem,enabled:Boolean,copy:()->Unit,remove:()->Unit,content:@Composable ()->Unit
){
    val feedback=LocalHapticFeedback.current
    val copyNow by rememberUpdatedState(copy)
    val removeNow by rememberUpdatedState(remove)
    // Passive history entries need neither a running animation channel nor
    // their own graphics layer. Only the sign of the drag affects composition.
    val offset=remember(item,enabled){mutableFloatStateOf(0f)}
    val side by remember(offset){derivedStateOf{offset.floatValue.compareTo(0f)}}
    val shape=RoundedCornerShape(14.dp)
    val clip=if(side==0)Modifier else Modifier.clip(shape)
    Box(Modifier.fillMaxWidth().then(clip).pointerInput(item,enabled){
        if(!enabled)return@pointerInput
        coroutineScope {
            var returning:Job?=null
            var origin=0f
            var moved=0f
            fun settle(){
                val from=offset.floatValue
                if(from==0f)return
                returning=launch{
                    animate(from,0f,animationSpec=tween(180,easing=homeCurve)){value,_->offset.floatValue=value}
                }
            }
            detectHorizontalDragGestures(
                onDragStart={returning?.cancel();origin=offset.floatValue;moved=0f},
                onDragCancel={settle()},
                onDragEnd={
                    // A second touch can interrupt the return but must not
                    // inherit any distance towards a copy or delete.
                    val action=clipDragAction(moved,size.width,offset.floatValue)
                    settle()
                    if(action!=ClipSwipe.None)feedback.performHapticFeedback(HapticFeedbackType.LongPress)
                    when(action){
                        ClipSwipe.Copy->copyNow()
                        ClipSwipe.Remove->removeNow()
                        ClipSwipe.None->Unit
                    }
                }
            ){change,amount->
                change.consume()
                val width=size.width.toFloat()
                moved=(moved+amount).coerceIn(-width,width)
                offset.floatValue=(origin+moved).coerceIn(-width,width)
            }
        }
    }){
        if(side!=0){
            val right=side>0
            val color=if(right)taskSuccessColor()else MaterialTheme.colorScheme.error
            Row(Modifier.matchParentSize().background(color.copy(alpha=.12f),shape)
                .border(.8.dp,color.copy(alpha=.28f),shape).padding(horizontal=18.dp),
                verticalAlignment=Alignment.CenterVertically,
                horizontalArrangement=Arrangement.spacedBy(7.dp,if(right)Alignment.Start else Alignment.End)){
                if(right)WorkspaceMark(Mark.Copy,Modifier.size(18.dp),color)
                Text(if(right)"复制"else"删除",color=color,fontSize=14.sp)
                if(!right)WorkspaceMark(Mark.Delete,Modifier.size(18.dp),color)
            }
        }
        val motion=if(side==0)Modifier else Modifier.graphicsLayer{translationX=offset.floatValue}
        Box(Modifier.fillMaxWidth().then(motion),contentAlignment=Alignment.CenterStart){
            content()
        }
    }
}
