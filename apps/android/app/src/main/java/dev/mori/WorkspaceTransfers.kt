package dev.mori

import androidx.activity.compose.BackHandler
import android.content.Intent
import androidx.compose.ui.focus.focusRequester
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneId
import java.time.Instant
import java.time.format.DateTimeFormatter


internal data class TransferIndex(
    val received:List<ReceivedFile> = emptyList(),
    val sent:List<SentFile> = emptyList(),
    val jobs:Map<String,OutgoingJob> = emptyMap(),
    val filtered:Boolean=false,
    val error:Boolean=false,
    val loading:Boolean=false,
    val filtering:Boolean=false
)
// A notification locates a row, it never opens or shares the document.
// Received rows are bound to the original peer and publication time.
internal data class FileArrival(val peer:String,val id:String,val sent:Boolean,val at:Long=0){
    fun matches(file:ReceivedFile)=!sent&&!file.deleted&&peer==file.peer&&id==file.id&&at==file.at
    fun row(index:TransferIndex,columns:Int,failures:Int):Int?{
        if(index.loading||index.error||index.filtering||columns<1)return null
        val i=if(sent)index.sent.indexOfFirst{it.id==id&&index.jobs[it.id]?.peer==peer}
            else index.received.indexOfFirst(::matches)
        return if(i<0)null else i/columns+(if(sent)0 else failures)
    }
}

internal fun transferIndex(peer:String,received:List<ReceivedFile>,sent:List<SentFile>,jobs:List<OutgoingJob>,
                           query:String,kind:Int,order:Int):TransferIndex{
    val current=jobs.filter{it.peer==peer&&it.phase!="removed"}.associateBy{it.id}
    val claimed=jobs.mapTo(hashSetOf()){it.id}
    val originals=sent.associateBy{it.id}
    val outgoing=current.values.map{job->
        originals[job.id]?.copy(at=job.updated)?:SentFile(job.id,job.name,job.size,job.updated,phase=job.phase)
    }+sent.filterNot{it.id in claimed}
    // Local, unpaired access and older receipts without a recorded computer remain available.
    val incoming=received.filter{!it.deleted&&(peer.isEmpty()||it.peer.isEmpty()||it.peer==peer)}
        .sortedByDescending{it.at}
    return TransferIndex(incoming,outgoing.sortedByDescending{it.at},current).visible(query,kind,order)
}

// The device membership, timestamps and job map only depend on the transfer
// snapshot. Searching a name must not reload the journal or sort both lists.
internal fun TransferIndex.visible(query:String,kind:Int,order:Int,sentTab:Boolean?=null):TransferIndex{
    if(loading||error||query.isBlank()&&kind==0&&order==0)return this
    return copy(
        received=if(sentTab==true)emptyList() else MoriLists.visible(received,query,kind,order,ReceivedFile::name,ReceivedFile::size),
        sent=if(sentTab==false)emptyList() else MoriLists.visible(sent,query,kind,order,SentFile::name,SentFile::size),
        filtered=query.isNotBlank()||kind!=0
    )
}

// Keep the last painted rows while a large name filter is being computed.
// This holder belongs to the visible page and selected workspace only.
internal class FileFilterFrame {
    private var last: TransferIndex?=null
    fun painted(index:TransferIndex){
        if(!index.filtering)last=index.takeUnless{it.loading||it.error}
    }
    fun pending():TransferIndex=last?.copy(filtering=true)?:TransferIndex(loading=true)
}

@Composable internal fun rememberFileIndex(owner:HomeScope,memory:HomeMemory,received:List<ReceivedFile>,
                                           sent:List<SentFile>,revision:Long,retry:Int):TransferIndex{
    val pages=memory.visiblePages
    var base by remember(owner,pages){
        val opened=if(owner.present(HomePage.Files))pages.transfers(received,sent,revision)else null
        mutableStateOf(opened?:TransferIndex(loading=true))
    }
    LaunchedEffect(owner,pages,received,sent,revision,retry){
        pages.transfers(received,sent,revision)?.let{base=it;return@LaunchedEffect}
        if(base.error)base=TransferIndex(loading=true)
        try{
            val next=withContext(Dispatchers.Default){
                val jobs=withContext(Dispatchers.IO){OutgoingJobs.all(owner.context)}
                transferIndex(owner.peer,received,sent,jobs,"",0,0)
            }
            if(owner.present(HomePage.Files)&&memory.visiblePages===pages&&
                OutgoingJobs.changes.value==revision&&owner.filesCurrent()){
                base=next
                pages.retain(VisibleWorkspacePages.Files(received,sent,revision,next))
            }
        }catch(e:CancellationException){throw e}
        catch(_:Exception){base=TransferIndex(error=true)}
    }
    val frame=remember(owner,pages,memory.filePane){FileFilterFrame()}
    val result=filteredTransfers(owner,memory,base,retry,pages,frame)
    SideEffect{frame.painted(result)}
    return result
}

@Composable private fun filteredTransfers(
    owner:HomeScope, memory:HomeMemory, source:TransferIndex, retry:Int,
    pages:VisibleWorkspacePages, frame:FileFilterFrame
):TransferIndex{
    val pane=memory.filePane
    val history=memory.sentTab
    val query=pane.fileQuery
    val kind=pane.fileKind
    val order=pane.fileOrder
    if(source.loading||source.error||query.isBlank()&&kind==0&&order==0)return source
    // Bound the work in the composing frame. A normal phone list can update
    // atomically with the text field, with no intervening blank frame.
    val small=remember(source,history){
        if(history)source.sent.size<=64&&source.sent.sumOf{it.name.length}<=8192
        else source.received.size<=64&&source.received.sumOf{it.name.length}<=8192
    }
    if(small)return remember(source,pane,query,kind,order,retry){
        try{source.visible(query,kind,order,history)}
        catch(_:Exception){TransferIndex(error=true)}
    }
    // Results for a superseded filter must not accept taps on a different file.
    var result by remember(owner,pages,source,pane,query,kind,order,retry){mutableStateOf(frame.pending())}
    LaunchedEffect(owner,pages,source,pane,query,kind,order,retry){
        try{
            val next=withContext(Dispatchers.Default){source.visible(query,kind,order,history)}
            if(owner.present(HomePage.Files)&&memory.visiblePages===pages&&
                memory.filePane===pane&&pane.fileQuery==query&&pane.fileKind==kind&&pane.fileOrder==order)result=next
        }catch(e:CancellationException){throw e}
        catch(_:Exception){result=TransferIndex(error=true)}
    }
    return result
}

@Composable internal fun TransferOptions(memory:FilePaneMemory){
    val focus=LocalFocusManager.current
    WorkspaceSearchToggle(memory.searchFiles,"搜索文件"){
        if(memory.searchFiles){focus.clearFocus();memory.resetFileSearch(close=true)}
        else{memory.searchFiles=true;memory.focusFileSearch=true}
    }
}

@Composable private fun FileFilters(memory:FilePaneMemory){
    var menu by remember{mutableStateOf(false)}
    fun title(selected:Boolean,name:String)=if(selected)"✓  "+name else name
    Box{
        WorkspaceAction(Mark.Filter,"文件类型与排序",tint=if(memory.fileKind!=0||memory.fileOrder!=0)
            MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant){menu=true}
        DropdownMenu(expanded=menu,onDismissRequest={menu=false}){
            MoriLists.kinds.forEachIndexed{i,name->
                DropdownMenuItem(text={Text(title(memory.fileKind==i,name))},onClick={memory.fileKind=i;menu=false})
            }
            HorizontalDivider()
            MoriLists.orders.forEachIndexed{i,name->
                DropdownMenuItem(text={Text(title(memory.fileOrder==i,name))},onClick={memory.fileOrder=i;menu=false})
            }
        }
    }
}

@Composable internal fun FileSearch(memory:FilePaneMemory){
    if(!memory.searchFiles)return
    val focus=LocalFocusManager.current
    BackHandler{focus.clearFocus();memory.resetFileSearch(close=true)}
    WorkspaceSearchField(memory.fileQuery,"搜索文件名",memory.focusFileSearch,{memory.focusFileSearch=false},
        filtered=memory.fileKind==0&&memory.fileOrder!=0,
        reset={memory.resetFileSearch()},change={text->
            memory.changeQuery(text){
                val list=memory.scroll
                list.layoutInfo.visibleItemsInfo.firstOrNull{it.index==list.firstVisibleItemIndex}?.key as? String
            }
        }){
        if(memory.fileKind in 1 until MoriLists.kinds.size){
            val name=MoriLists.kinds[memory.fileKind]
            val colors=MaterialTheme.colorScheme
            Surface(onClick={memory.fileKind=0},modifier=Modifier.semantics{contentDescription="取消${name}筛选"},shape=RoundedCornerShape(10.dp),
                color=colors.primaryContainer,contentColor=colors.onPrimaryContainer){
                Row(Modifier.padding(horizontal=9.dp,vertical=8.dp),verticalAlignment=Alignment.CenterVertically){
                    Text(name,fontSize=13.sp,fontWeight=FontWeight.Medium,maxLines=1)
                    Spacer(Modifier.width(5.dp))
                    MoriGlyph("close",Modifier.size(15.dp),colors.onPrimaryContainer)
                }
            }
        }
        FileFilters(memory)
    }
}

// A grid row can start before the file that was at the top in list mode.
// Keep that file's column when switching straight back. Transfer failures
// are full-width header rows and are never multiplied by the column count.
internal class FileRowAnchor{
    private var item=0
    fun move(first:Int,headers:Int,from:Int,to:Int,count:Int):Int{
        if(first<headers||count==0){item=0;return first}
        val row=first-headers
        if(item/from!=row||item>=count)item=(row*from).coerceAtMost(count-1)
        return headers+item/to
    }
}

private val transferClock=DateTimeFormatter.ofPattern("HH:mm",java.util.Locale.ROOT)
internal fun fileStamp(at:Long,today:LocalDate,zone:ZoneId):String {
    if(at<=0)return ""
    val local=Instant.ofEpochMilli(at).atZone(zone)
    val date=local.toLocalDate()
    return when{
        date==today->local.format(transferClock)
        date==today.minusDays(1)->"昨天 "+local.format(transferClock)
        date.year==today.year->"${date.monthValue}/${date.dayOfMonth} "+local.format(transferClock)
        else->"${date.year}/${date.monthValue}/${date.dayOfMonth}"
    }
}

internal data class TransferDetail(val status:String,val stamp:String,val bytes:String){
    val full=listOf(status,stamp,bytes).filter(String::isNotEmpty).joinToString(" · ")
    // Keep a number with its unit and avoid a lone separator on line two.
    fun visible(ems:Float,grid:Boolean):String{
        if(stamp.isEmpty())return full
        val shortTime=stamp.removePrefix("昨天 ")
        val compact=if(stamp!=shortTime)"昨 $shortTime" else stamp
        fun width(value:String):Float{
            var amount=0f
            for(c in value)amount+=when{c.code>=0x2e80->1.04f;c.isWhitespace()||c in ".·/:"->.32f;else->.6f}
            return amount
        }
        if(width(full)<=ems)return full
        val timing="$compact · $bytes"
        if(status.isNotEmpty()){
            if(width(timing)<=ems)return "$status\n$timing"
            if(width("$status · $bytes")<=ems)return "$status · $bytes\n$stamp"
            return "$status\n$stamp"
        }
        if(!grid||width(timing)<=ems)return timing
        return "$stamp\n$bytes"
    }
}
@Composable internal fun transferDetail(memory:HomeMemory,at:Long,bytes:Long,status:String=""):TransferDetail{
    val today=memory.today
    val zone=memory.calendarZone
    return remember(at,bytes,status,today,zone){
        TransferDetail(status,fileStamp(at,today,zone),fileSize(bytes))
    }
}
internal fun deliveryLabel(file:SentFile,job:OutgoingJob?,active:FileTransferState):String{
    if(job==null)return file.phase
    if(active.busy&&active.transferId==job.id&&job.phase in setOf("queued","sending","paused")){
        active.step?.let{return it.rowLabel}
    }
    return when(outgoingPresentationState(job.phase,job.id,active)){
        "queued"->"等待发送"
        "transferring"->"正在发送"
        "awaitingReceipt"->"等待电脑确认"
        "saved"->"电脑已保存"
        "interrupted"->"等待续传"
        "cancelled"->"已取消"
        "failed"->"发送失败"
        else->"发送状态待确认"
    }
}

internal fun sentActions(owner:HomeScope,file:SentFile,job:OutgoingJob?,available:Boolean):FileActions {
    val free=file.id !in SentFiles.inUse
    return FileActions(sent=true,hasCopy=available,
        remove=free&&(job==null||job.phase in setOf("sent","failed","cancelled")),
        retry=free&&available&&owner.peer.isNotEmpty()&&(job==null||canRetryOutgoing(job.phase,true,false)))
}

internal class SentOperation(val file:SentFile,val job:OutgoingJob?,val action:FileOp,val actions:FileActions,
    val preview:String?=null){
    fun matches(current:OutgoingJob?, peer:String, currentActions:FileActions):Boolean {
        if(actions!=currentActions)return false
        if(current==null||job==null)return job==null&&current==null
        return current.peer==peer && current.peer==job.peer && current.id==file.id &&
            current.wire==job.wire && current.phase==job.phase && current.phase!="removed" &&
            current.hash==job.hash && current.camera==job.camera && current.size==file.size && current.name==file.name
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun SentFileAction(owner:HomeScope,op:SentOperation,active:FileTransferState,
                                       close:()->Unit,feedback:(String)->Unit){
    val file=op.file
    val job=op.job
    val details=op.action==FileOp.Details
    val c=LocalContext.current
    val scope=rememberCoroutineScope()
    var confirm by remember(op){mutableStateOf(when{
        op.action==FileOp.Delete->"remove"
        op.action==FileOp.Retry&&job==null->"retry"
        else->""
    })}
    var busy by remember{mutableStateOf(false)}
    var error by remember{mutableStateOf("")}
    suspend fun <T> access(operation:(OutgoingJob?)->T):T=withContext(Dispatchers.IO){
        synchronized(Bridge){
            check(owner.filesCurrent())
            val current=OutgoingJobs.get(c,file.id)
            check(op.matches(current,owner.peer,sentActions(owner,file,current,SentFiles.originalFile(c,file)!=null)))
            if(current==null)check(SentFiles.files.value.any{it.id==file.id&&it.original==file.original})
            check(!op.actions.hasCopy||SentFiles.files.value.any{
                it.id==file.id&&it.original==file.original&&it.name==file.name&&it.size==file.size
            })
            operation(current)
        }
    }
    fun run(action:String){
        if(busy)return
        busy=true
        scope.launch{
            try{
                when(action){
                    "remove"->{
                        access{current->if(current==null)SentFiles.remove(c,file.id)else OutgoingJobs.remove(c,file.id)}
                        feedback(if(op.actions.hasCopy)"已删除本机副本和发送记录" else "已移除本机发送记录")
                    }
                    "retry"->{
                        access{current->check(current?.phase==job?.phase&&owner.current())}
                        FileTransferService.retry(c,file.id){owner.current()}
                        close()
                    }
                    else->{
                        val intent=access{SentFiles.originalIntent(c,file)}
                        check(owner.filesCurrent())
                        if(action=="share"){
                            val share=Intent(Intent.ACTION_SEND).setType(intent.type?:"application/octet-stream")
                                .putExtra(Intent.EXTRA_STREAM,checkNotNull(intent.data)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                            share.clipData=android.content.ClipData.newRawUri("file",checkNotNull(intent.data))
                            c.startActivity(Intent.createChooser(share,"分享文件"))
                        }else c.startActivity(intent)
                        close()
                    }
                }
            }catch(e:CancellationException){throw e}
            catch(e:Exception){error=(e as? BridgeFailure)?.message?:"文件或当前电脑已变化，请重新选择。"}
            finally{busy=false}
        }
    }
    LaunchedEffect(op){
        when(op.action){
            FileOp.Open -> run("open")
            FileOp.Share -> run("share")
            FileOp.Retry -> if(job!=null)run("retry")
            else -> Unit
        }
    }
    fun dismiss(){
        if(busy)return
        confirm=""
        if(!details)close()
    }
    if(details)ModalBottomSheet(onDismissRequest={if(!busy)close()},containerColor=MaterialTheme.colorScheme.surface){
        Column(Modifier.fillMaxWidth().padding(horizontal=20.dp).navigationBarsPadding().verticalScroll(rememberScrollState())){
            FileArtwork(file.name,op.preview,file.size,Modifier.size(100.dp))
            Text(file.name,style=MaterialTheme.typography.titleMedium)
            Text(deliveryLabel(file,job,active)+" · "+fileSize(file.size),color=MaterialTheme.colorScheme.onSurfaceVariant)
            if(job!=null&&job.error.isNotEmpty())Text(job.error,fontSize=13.sp)
            ErrorLine(error)
        }
    }
    if(error.isNotEmpty()&&!details){
        LaunchedEffect(error){feedback(error)}
    }else if(confirm=="remove"){
        DeleteFilePrompt(file.name,op.actions,busy,::dismiss){confirm="";run("remove")}
    }else if(confirm=="retry"){
        AlertDialog(onDismissRequest=::dismiss,title={Text("发送到当前电脑？")},
            text={Text("这条旧记录没有保存原接收设备。文件将发送到当前电脑。")},
            confirmButton={TextButton(enabled=!busy,onClick={confirm="";run("retry")}){Text("发送")}},
            dismissButton={TextButton(enabled=!busy,onClick=::dismiss){Text("取消")}})
    }
}
