package dev.mori

import android.Manifest
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.mori.MoriMaintenance as Policy
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable internal fun LinkSwitch(title:String,value:Boolean,note:String,enabled:Boolean,change:(Boolean)->Unit){
    Row(Modifier.fillMaxWidth().heightIn(min=if(note.isBlank())56.dp else 72.dp)
        .toggleable(value,enabled=enabled,role=Role.Switch,onValueChange=change),verticalAlignment=Alignment.CenterVertically){
        Column(Modifier.weight(1f).padding(vertical=7.dp).padding(end=12.dp)){
            Text(title,fontSize=15.sp,lineHeight=22.5.sp,fontWeight=FontWeight.Medium)
            if(note.isNotBlank())Text(note,color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=13.sp,lineHeight=18.2.sp)
        }
        MoriSwitch(value,change,enabled=enabled,label=title,rowHandlesTap=true)
    }
}

internal data class LibraryScope(val label:String,val shared:Boolean)

internal fun mediaScope(bits:Int):String = when{
    bits and Policy.IMAGES!=0 && bits and Policy.VIDEO!=0 -> "全部照片与视频"
    bits and Policy.SELECTED!=0 -> "部分照片或视频"
    bits and Policy.IMAGES!=0 -> "全部照片"
    bits and Policy.VIDEO!=0 -> "全部视频"
    else -> ""
}

internal fun libraryScope(enabled:Boolean,sharing:Boolean,bits:Int,folders:Int):LibraryScope {
    if(!enabled)return LibraryScope("未开启",false)
    val scope=buildList {
        if(sharing)mediaScope(bits).takeIf{it.isNotBlank()}?.let{add(it)}
        if(folders>0)add("$folders 个文件夹")
    }
    return LibraryScope(scope.joinToString(" · ").ifEmpty{"未共享内容"},scope.isNotEmpty())
}

@Composable internal fun LinkPermissions(
    owner:HomeScope,version:Int,busy:Boolean,changed:()->Unit,
    accessibility:()->Unit,permissionAudio:()->Unit,overlay:()->Unit,
    library:()->Unit,messageDetails:Boolean,verification:@Composable ()->Unit
){
    val c=owner.context
    val scope=rememberCoroutineScope()
    val paired=owner.peer.isNotBlank()
    val clip=remember(owner,version){ComputerAccess.allowed(c,ComputerAccess.CLIPBOARD,owner.peer)}
    val control=remember(owner,version){ComputerAccess.allowed(c,ComputerAccess.CONTROL,owner.peer)}
    val access=MoriAccessibilityService.current!=null
    val permitted=c.checkSelfPermission(Manifest.permission.RECORD_AUDIO)==PackageManager.PERMISSION_GRANTED
    val status by CompanionLink.state.collectAsState()
    val desktopPaste by CompanionLink.pasteActive.collectAsState()
    val projecting by remember { MirrorService.state.map{it.active}.distinctUntilChanged() }
        .collectAsState(MirrorService.state.value.active)
    val libraryStatus by produceState(LibraryScope("",false),owner,version) {
        if(!owner.current())return@produceState
        val result=withContext(Dispatchers.IO){
            val enabled=ComputerAccess.allowed(c,ComputerAccess.LIBRARY,owner.peer)
            val sharing=enabled&&ComputerAccess.allowed(c,ComputerAccess.MEDIA,owner.peer)
            runCatching {
                libraryScope(enabled,sharing,if(sharing)PhoneLibrary.permissionBits(c)else 0,
                    if(enabled)PhoneLibrary.roots(c,owner.peer).size else 0)
            }.getOrElse{LibraryScope("待确认",false)}
        }
        if(owner.current())value=result
    }
    var writing by remember(owner){mutableStateOf(false)}
    var feedback by remember(owner){mutableStateOf("")}
    val enabled=paired&&!busy&&!writing
    fun change(clipboard:Boolean,on:Boolean){
        if(!enabled||writing||!owner.present(HomePage.Settings))return
        writing=true
        feedback=""
        scope.launch{
            try{
                val saved=owner.guarded{
                    if(clipboard)CompanionLink.setEnabled(c,on)else CompanionLink.setControl(c,on)
                }
                if(!saved)feedback="当前电脑已变化，请重新选择。"
                if(owner.current())changed()
            }catch(e:kotlinx.coroutines.CancellationException){throw e}
            catch(_:Exception){feedback="设置未保存，请重新检查连接。"}
            finally{writing=false}
        }
    }
    val showAccess=(clip||control)&&!access
    val showOverlay=clip&&!Settings.canDrawOverlays(c)&&status.capture.contains("阻止")
    val prior=(if(showAccess)1 else 0)+(if(showOverlay)1 else 0)
    MoriGroup{
        val note=when{
            !paired->"连接电脑后可用"
            clip && !status.connected->"等待电脑连接"
            clip && desktopPaste==false->"请在电脑的「设置 → 同步」中开启"
            else->"历史记录单独同步"
        }
        LinkSwitch("跨设备粘贴",clip,note,enabled){change(true,it)}
        MoriLine()
        LinkSwitch("允许电脑控制",control,if(control&&projecting)"关闭会结束当前投屏"else"",enabled){change(false,it)}
        if(showAccess){
            MoriLine(1)
            MoriRow("允许无障碍服务","去开启",accessibility)
        }
        if(showOverlay){
            MoriLine(if(showAccess)2 else 1)
            MoriRow("剪贴板读取受限","查看授权",overlay)
        }
        MoriLine(1+prior)
        PermissionRow("投屏声音",permitted,!busy,permissionAudio,unavailable="未授权")
        MoriLine(2+prior)
        SettingsLink("电脑浏览手机文件",libraryStatus.label,!busy,libraryStatus.shared,library)
        MoriLine(3+prior)
        verification()
        MoriLine(4+prior)
        MessagePreferences(messageDetails,!busy)
    }
    ErrorLine(feedback)
}
