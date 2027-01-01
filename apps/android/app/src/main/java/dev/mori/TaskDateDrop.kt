package dev.mori

import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import java.time.LocalDate

/** The menu and list have different Android windows. Store only the clipped
 * rectangles on screen, never a view, an Activity or a copy of the text. */
internal class TaskDateDrop {
    enum class Zone { Trigger, QuickToday, Previous, Next, Today, Date, Panel }
    data class Target(val zone:Zone,val date:LocalDate?=null)
    private val targets=linkedMapOf<Target,Rect>()
    private val panel=Target(Zone.Panel)
    private var point:Offset?=null
    val destination:LocalDate?
        get()=when(hover?.zone){
            Zone.QuickToday -> if(active&&!opened)hover?.date else null
            Zone.Today,Zone.Date -> if(active&&opened)hover?.date else null
            else -> null
        }
    var scrollEdge by mutableIntStateOf(0)
        private set
    var listOrigin=Offset.Zero
    var active by mutableStateOf(false)
        private set
    var hover by mutableStateOf<Target?>(null)
        private set
    var opened by mutableStateOf(false)
        private set

    fun start(){
        reset()
        active=true
    }
    fun register(target:Target,rect:Rect?){
        if(rect!=null&&!rect.isEmpty)targets[target]=rect else targets.remove(target)
        if(active&&point!=null)locate()
    }
    fun open(){
        if(active&&hover?.zone==Zone.Trigger){
            opened=true
            locate()
        }
    }
    private fun locate(){
        val at=point?:return
        val bounds=targets[panel]?.takeIf{opened&&it.contains(at)}
        hover=if(!opened){
            targets.entries.firstOrNull{
                (it.key.zone==Zone.Trigger||it.key.zone==Zone.QuickToday)&&it.value.contains(at)
            }?.key
        }else{
            if(bounds==null)null else targets.entries.firstOrNull{
                it.key.zone!=Zone.Panel&&it.key.zone!=Zone.Trigger&&it.key.zone!=Zone.QuickToday&&it.value.contains(at)
            }?.key?:panel
        }
        scrollEdge=when{
            bounds==null || (hover?.zone!=Zone.Panel&&hover?.zone!=Zone.Date) -> 0
            at.y<bounds.top+bounds.height/14 -> -1
            at.y>bounds.bottom-bounds.height/14 -> 1
            else -> 0
        }
    }
    fun move(local:Offset){
        if(!active)return
        point=listOrigin+local
        locate()
    }
    fun reset(){
        active=false
        opened=false
        hover=null
        scrollEdge=0
        point=null
    }
}

@Composable internal fun Modifier.dayTarget(drop:TaskDateDrop,zone:TaskDateDrop.Zone,day:LocalDate?=null):Modifier{
    if(zone!=TaskDateDrop.Zone.Trigger&&zone!=TaskDateDrop.Zone.QuickToday&&!drop.opened)return this
    val key=remember(zone,day){TaskDateDrop.Target(zone,day)}
    DisposableEffect(drop,key){onDispose{drop.register(key,null)}}
    return onGloballyPositioned{coords->
        val offset=coords.localToScreen(Offset.Zero)-coords.localToWindow(Offset.Zero)
        drop.register(key,coords.boundsInWindow().translate(offset))
    }
}
