package dev.mori

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.clickable
import androidx.compose.ui.semantics.Role
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import android.os.CancellationSignal
import dev.mori.MoriMaintenance as Policy

internal data class FolderRow(val uri:String,val label:String,val place:String="")

// The parent is only shown locally and only for otherwise identical labels.
// Never send it as the display name of a folder shared with the computer.
internal fun distinguishFolders(rows:List<FolderRow>,location:(String)->List<String>):List<FolderRow>{
    val names=rows.groupBy{it.label.trim().lowercase()}
    val paths=rows.filter{names.getValue(it.label.trim().lowercase()).size>1}
        .associateWith{folder->
            val path=location(folder.uri).map{part->part.filterNot{it.isISOControl()}.trim()}.filter{it.isNotEmpty()}
            if(path.size>1&&path.last().equals(folder.label,true))path.dropLast(1) else path
        }
    return rows.map{folder->
        val path=paths[folder]?:return@map folder
        val others=names.getValue(folder.label.trim().lowercase()).filter{it.uri!=folder.uri}
        val len=(1..path.size).firstOrNull{depth->others.none{paths.getValue(it).takeLast(depth)==path.takeLast(depth)}}
        val place=if(len!=null)path.takeLast(len).joinToString(" / ") else {
            val number=1+others.count{it.uri<folder.uri}
            (path.lastOrNull()?:"文件夹")+" · "+number
        }
        folder.copy(place=place)
    }
}

private fun parentPath(source:String):List<String> = runCatching {
    val tree=android.net.Uri.parse(source)
    if(tree.authority!="com.android.externalstorage.documents")return@runCatching emptyList()
    val path=android.provider.DocumentsContract.getTreeDocumentId(tree)
    val volume=if(path.substringBefore(':')=="primary")"手机存储" else "外部存储"
    listOf(volume)+path.substringAfter(':',"").split('/')
}.getOrDefault(emptyList())

internal fun changedFolderName(name:String,current:String):Boolean{
    val next=name.trim()
    return next.isNotEmpty()&&next!=current.trim()&&next.length<=80&&next.none{it.isISOControl()}
}

@Composable internal fun SharedFolderLine(folder:FolderRow,enabled:Boolean,manage:()->Unit,menu:@Composable ()->Unit){
    Row(Modifier.fillMaxWidth().heightIn(min=56.dp)
        .clickable(enabled=enabled,role=Role.Button,onClickLabel="管理文件夹",onClick=manage)
        .padding(vertical=7.dp),verticalAlignment=Alignment.CenterVertically){
        Column(Modifier.weight(1f).padding(end=10.dp)){
            Text(folder.label,maxLines=2,fontSize=15.sp,lineHeight=22.sp,overflow=TextOverflow.Ellipsis)
            if(folder.place.isNotEmpty())Text(folder.place,fontSize=13.sp,lineHeight=19.sp,
                color=MaterialTheme.colorScheme.onSurfaceVariant,maxLines=2,overflow=TextOverflow.Ellipsis)
        }
        Box(Modifier.width(30.dp),contentAlignment=Alignment.Center){
            MoriGlyph("more",color=MaterialTheme.colorScheme.onSurfaceVariant)
            menu()
        }
    }
}
private enum class FolderAction{Rename,Remove}

@Composable internal fun LibraryPermissions(owner:HomeScope,requests:WorkspaceRequests,resume:Int){
    val c=LocalContext.current
    val names by RememberedComputers.rows.collectAsState()
    val computer=names.firstOrNull{it.id==owner.peer}?.name?:"当前电脑"
    var roots by remember(owner){mutableStateOf<List<FolderRow>?>(null)}
    var failure by remember(owner){mutableStateOf("")}
    var refresh by remember(owner){mutableIntStateOf(0)}
    var editing by remember(owner){mutableStateOf<Pair<FolderRow,FolderAction>?>(null)}
    val revision=requests.revision
    val busy=requests.busy
    val plan=remember(owner,resume,revision,busy,roots){
        requests.library(owner,roots?.size?:0)
    }
    val enabled=owner.peer.isNotEmpty()&&ComputerAccess.allowed(c,ComputerAccess.LIBRARY,owner.peer)
    val mediaLabel=remember(owner,resume,revision){mediaScope(PhoneLibrary.permissionBits(c))}
    val media=mediaLabel.isNotEmpty()
    val notice=requests.notice(HomePage.Library)
    LaunchedEffect(owner,resume,refresh,revision){
        if(!owner.current()){roots=emptyList();return@LaunchedEffect}
        failure=""
        roots=null
        val signal=CancellationSignal()
        val timeout=launch{delay(5000);signal.cancel()}
        try{
            val rows=withContext(Dispatchers.IO){
                val folders=PhoneLibrary.roots(c,owner.peer).take(8).map{
                    ensureActive()
                    owner.checkCurrent()
                    FolderRow(it,PhoneLibrary.rootName(c,it,signal,owner.peer))
                }
                distinguishFolders(folders,::parentPath)
            }
            if(owner.current()){
                roots=rows
                if(editing?.first !in rows)editing=null
            }
        }catch(e:CancellationException){throw e}
        catch(_:Exception){failure="暂时无法读取共享文件夹。"}
        finally{timeout.cancel();signal.cancel()}
    }
    MoriGroup{
        LinkSwitch("允许电脑浏览",enabled,when{
            owner.peer.isBlank()->"请先连接电脑"
            enabled->"「"+computer+"」可查看并保存共享内容"
            else->"开启后允许「"+computer+"」查看共享内容"
        },plan and Policy.TOGGLE_BROWSE!=0){on->
            requests.change(owner){
                PhoneLibrary.setEnabled(c,on)
                if(on)runCatching{BackgroundSyncService.start(c)}
            }
        }
        if(enabled){
            MoriLine()
            LinkSwitch("照片与视频",plan and Policy.MEDIA_ON!=0,
                when {
                    !media -> "开启后选择共享范围"
                    plan and Policy.MEDIA_ON!=0 -> mediaLabel
                    else -> "开启后共享"+mediaLabel
                },
                plan and Policy.TOGGLE_MEDIA!=0){on->
                if(on&&plan and Policy.ASK!=0)requests.pick(owner,Policy.ENABLE_PHOTOS)
                else requests.change(owner){PhoneLibrary.setMediaShared(c,on)}
            }
            if(plan and Policy.MEDIA_ON!=0){
                TextButton(enabled=!busy,onClick={
                    if(plan and Policy.FULL!=0)requests.systemSettings(owner)
                    else requests.pick(owner,Policy.ADJUST_PHOTOS)
                }){Text("调整系统授权范围")}
            }else if(!media&&notice.isNotEmpty()){
                TextButton(enabled=!busy,onClick={requests.systemSettings(owner)}){Text("打开系统应用设置")}
            }
        }
    }
    Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
        Text(roots?.let{"文件夹 "+it.size+"/8"}?:"文件夹",Modifier.weight(1f),color=MaterialTheme.colorScheme.onSurfaceVariant)
        if((roots?.size?:0)<8)FilledTonalButton(
            enabled=roots!=null&&plan and Policy.ADD_ROOT!=0,
            onClick={requests.pick(owner,Policy.PICK_FOLDER)}
        ){Text("添加文件夹")}
    }
    MoriGroup{
        if(failure.isNotEmpty()){
            TextButton(onClick={refresh++}){Text("重新读取")}
        }else if(roots==null)ListProgress("正在读取共享文件夹",Modifier.heightIn(min=56.dp))
        else if(roots.isNullOrEmpty())Text(if(enabled)"暂无共享文件夹"else"开启浏览后，共享在此添加的文件夹。",
            Modifier.padding(vertical=18.dp),fontSize=14.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
        roots.orEmpty().forEachIndexed{i,folder->
            if(i>0)MoriLine()
            key(folder.uri){
                var menu by remember{mutableStateOf(false)}
                val available=plan and Policy.MANAGE_ROOT!=0
                SharedFolderLine(folder,available,{menu=true}){
                    DropdownMenu(expanded=menu&&available,onDismissRequest={menu=false}){
                        DropdownMenuItem(enabled=menu&&available,text={Text("修改显示名称")},onClick={menu=false;editing=folder to FolderAction.Rename})
                        DropdownMenuItem(enabled=menu&&available,text={Text("移除",color=MaterialTheme.colorScheme.error)},onClick={menu=false;editing=folder to FolderAction.Remove})
                    }
                }
            }
        }
    }
    ErrorLine(failure.ifEmpty{notice})
    editing?.let{(folder,op)->
        val rename=op==FolderAction.Rename
        var name by remember(folder.uri){mutableStateOf(folder.label)}
        var submitted by remember(folder.uri){mutableStateOf(false)}
        AlertDialog(onDismissRequest={if(!busy)editing=null},
            title={Text(if(rename)"修改显示名称"else"移除共享文件夹？")},
            text={Column{
                if(rename)OutlinedTextField(name,{if(it.length<=maxOf(80,name.length))name=it},label={Text("显示名称")},singleLine=true)
                else Text("「"+computer+"」将不能再浏览「"+folder.label+"」。手机上的文件和其他电脑的授权会保留。")
                if(folder.place.isNotEmpty())Text(folder.place,Modifier.padding(top=8.dp),
                    fontSize=13.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
                if(submitted)ErrorLine(notice)
            }},
            confirmButton={TextButton(enabled=!busy&&(!rename||changedFolderName(name,folder.label)),onClick={
                submitted=true
                val value=name.trim()
                requests.change(owner,done={editing=null}){
                    check(folder.uri in PhoneLibrary.roots(c,owner.peer))
                    if(rename)PhoneLibrary.renameRoot(c,folder.uri,value)
                    else PhoneLibrary.removeRoot(c,folder.uri)
                }
            }){Text(if(rename)"保存"else"移除",color=if(!rename&&!busy) MaterialTheme.colorScheme.error else androidx.compose.ui.graphics.Color.Unspecified)}},
            dismissButton={TextButton(enabled=!busy,onClick={editing=null}){Text("取消")}})
    }
}
