package dev.mori

import android.content.ClipData
import android.content.ClipboardManager
import android.os.PersistableBundle
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.key.*
import androidx.compose.ui.layout.layout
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
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import java.time.LocalDate
import java.time.ZoneId
import java.time.Instant
import java.time.format.DateTimeFormatter

/** Never put draft text or history queries in Android saved instance state. */
/** One process-local workspace. No draft text, clipboard data or URI grants
 * are written to the saved-instance bundle. Configuration changes retain
 * the same object, while a new peer or generation retires it immediately. */
internal class WorkspaceMemory:androidx.lifecycle.ViewModel(){
    companion object {
        // A remote computer may ask this phone to change workspaces while
        // the user is typing. Keep only weak references, never draft text.
        private val owners=java.util.WeakHashMap<HomeMemory,Pair<String,Long>>()
        fun canLeaveForRemote(id:String,epoch:Long):Boolean = synchronized(owners) {
            owners.none { (memory,owner) ->
                owner.first==id && owner.second==epoch && (
                    memory.hasPendingTask() || memory.attachment!=null ||
                    memory.writingTask.value || memory.editorSaving.value ||
                    memory.queuedClips.isNotEmpty() || memory.removingClips)
            }
        }
    }
    private var retained:HomeMemory?=null
    private var peer=""
    private var generation=-1L

    fun bind(id:String,epoch:Long):HomeMemory{
        retained?.let{if(peer==id&&generation==epoch)return it}
        retire()
        peer=id
        generation=epoch
        return HomeMemory().also{
            retained=it
            synchronized(owners){owners[it]=id to epoch}
        }
    }
    fun syncCalendar(){retained?.syncCalendar()}
    fun hide(){retained?.discardPages()}
    fun retire(){
        retained?.let { memory ->
            synchronized(owners){owners.remove(memory)}
            memory.dispose()
        }
        retained=null
    }
    override fun onCleared(){retire()}
}

// Keep search and reading position with the direction that owns them.
// The display preference (grid/list) is common to both directions.
internal class FilePaneMemory {
    private data class ReadPoint(val id:String,val offset:Int,val columns:Int,val kind:Int,val order:Int)
    private var beforeSearch:ReadPoint?=null
    var fileQuery by mutableStateOf("")
    var searchFiles by mutableStateOf(false)
    var fileKind by mutableIntStateOf(0)
    var fileOrder by mutableIntStateOf(0)
    var focusFileSearch=false
    val scroll=LazyListState()
    private var filter=Triple("",0,0)
    private var columns=0
    private var anchor=FileRowAnchor()

    // Capture the visible stable key before Compose swaps in filtered rows.
    // Do not keep a transfer, its URI or the old result set alive.
    fun changeQuery(text:String, firstKey:()->String?){
        if(fileQuery.isBlank() && text.isNotBlank()){
            beforeSearch=if(scroll.firstVisibleItemIndex>0 || scroll.firstVisibleItemScrollOffset>0){
                firstKey()?.takeIf{it.startsWith("files:")}?.let{
                    ReadPoint(it.removePrefix("files:"),scroll.firstVisibleItemScrollOffset,columns,fileKind,fileOrder)
                }
            }else null
        }
        fileQuery=text
    }

    fun resetFileSearch(close:Boolean=false){
        fileQuery=""
        fileKind=0
        fileOrder=0
        if(close){
            searchFiles=false
            focusFileSearch=false
        }
    }

    fun fileFilterChanged():Boolean{
        if(filter.first==fileQuery&&filter.second==fileKind&&filter.third==fileOrder)return false
        filter=Triple(fileQuery,fileKind,fileOrder)
        return true
    }

    fun layout(next:Int,headers:Int,count:Int,indexOf:(String)->Int={-1}){
        if(fileFilterChanged()){
            anchor=FileRowAnchor()
            val saved=beforeSearch?.takeIf{it.kind==fileKind&&it.order==fileOrder}
            beforeSearch=if(fileQuery.isBlank()) null else saved
            val index=if(fileQuery.isBlank()&&saved!=null)indexOf(saved.id) else -1
            if(index in 0 until count && saved!=null){
                scroll.requestScrollToItem(headers+index/next,if(saved.columns==next)saved.offset else 0)
            }else scroll.requestScrollToItem(0)
        }else if(columns>0&&columns!=next&&count>0){
            scroll.requestScrollToItem(anchor.move(scroll.firstVisibleItemIndex,headers,columns,next,count))
        }
        columns=next
    }

    fun reset(){
        beforeSearch=null
        resetFileSearch(close=true)
        filter=Triple("",0,0)
        columns=0
        anchor=FileRowAnchor()
        scroll.requestScrollToItem(0)
    }
}

internal class HomeMemory {
    var visiblePages=VisibleWorkspacePages()
        private set
    fun discardPages(){visiblePages=VisibleWorkspacePages()}

    val filesInTodo=AttachmentViewerState()
    var calendarZone by mutableStateOf(ZoneId.systemDefault())
        private set
    var today by mutableStateOf(LocalDate.now(calendarZone))
        private set
    // Owned by this workspace generation. Keep references to picker grants
    // and temporary camera files, never image buffers or saved-instance text.
    private class DayInput(
        val text:TextFieldValue, val parser:QuickTodoInput, val match:QuickTodoInput.Match?,
        val labels:List<String>?, val person:String?, val files:List<TaskAsset>
    )
    private val otherDays=mutableStateMapOf<LocalDate,DayInput>()
    private var date by mutableStateOf(today)
    var day:LocalDate
        get()=date
        set(value){
            if(date==value)return
            if(hasComposerDraft()){
                otherDays[date]=DayInput(draftField.copy(composition=null),parser,match,
                    chosenLabels,chosenPerson,draftFiles)
            }
            val next=otherDays.remove(value)
            date=value
            hideCompleted.value=false
            todos.requestScrollToItem(0)
            draftField=next?.text?:TextFieldValue()
            parser=next?.parser?:QuickTodoInput()
            match=next?.match
            chosenLabels=next?.labels
            chosenPerson=next?.person
            draftFiles=next?.files.orEmpty()
        }

    fun hasDraftOn(value:LocalDate)=value in otherDays
    private fun retainsPhoto(id:String)=draftFiles.any{it.id==id} ||
        otherDays.values.any{entry->entry.files.any{it.id==id}}

    fun hasComposerDraft()=draftField.text.isNotEmpty() || draftField.composition!=null ||
        draftFiles.isNotEmpty() || draftLabels.isNotEmpty() || draftPerson.isNotBlank()
    fun canFollowTask(target:TodoDestination)=
        inlineTask==null && (target.day==day.toString() || attachment==null)
    fun hasPendingTask()=hasComposerDraft() || otherDays.isNotEmpty() || edited() ||
        inlineTask?.let{inlineText.text!=it.text}==true
    fun syncCalendar(zone:ZoneId=ZoneId.systemDefault(),current:LocalDate=LocalDate.now(zone)){
        if(current==today && zone==calendarZone)return
        // Keep a deliberately selected date, even if the text field is empty
        // and only an attachment, assignee or label has been prepared.
        val follow=day==today && editor==null && inlineTask==null && attachment==null &&
            !writingTask.value && !editorSaving.value && !hasComposerDraft()
        today=current
        calendarZone=zone
        if(follow)day=current
        discardPages()
    }
    private var parser=QuickTodoInput()
    var match by mutableStateOf<QuickTodoInput.Match?>(null)
        private set
    var draftField by mutableStateOf(TextFieldValue())
        private set
    fun typeDraft(value:TextFieldValue){
        if(value.text.length>8448)return
        val changed=value.text!=draftField.text||value.composition!=draftField.composition
        draftField=value
        if(changed&&value.composition==null)parseDraft()
    }
    fun parseDraft(dismiss:Boolean=false){
        if(draftField.composition==null)match=parser.update(draftField.text,day,dismiss,
            labels=chosenLabels.orEmpty(),person=chosenPerson.orEmpty())
    }
    private var chosenLabels by mutableStateOf<List<String>?>(null)
    private var chosenPerson by mutableStateOf<String?>(null)
    val draftLabels get()=match?.labels?:chosenLabels.orEmpty()
    val draftPerson get()=match?.person?:chosenPerson.orEmpty()
    var draftFiles by mutableStateOf<List<TaskAsset>>(emptyList())
        private set
    fun quickTask():TaskDraft{
        val task=TaskDraft.fresh(day,draft,draft)
        val parsed=match?.apply(task)?:task
        val fallback=if(draftFiles.size>1)draftFiles.size.toString()+" 个附件" else draftFiles.firstOrNull()?.name.orEmpty()
        return parsed.withLabels(draftLabels).copy(text=parsed.text.ifBlank{fallback},person=draftPerson,assets=draftFiles)
    }
    fun detailsDraft()=TaskDraft.fresh(day,draft,draft).withLabels(chosenLabels.orEmpty()).copy(person=chosenPerson.orEmpty())
    fun takeDetails(value:TaskDraft){
        check(value.version==null&&value.sourceDraft==draft)
        chosenLabels=value.labelValues()
        chosenPerson=value.person.trim()
        parseDraft()
    }
    fun takeFiles(value:TaskDraft){
        check(value.version==null&&value.sourceDraft==draft&&value.assets.size<=8)
        draftFiles=value.assets
    }
    fun removeFile(item:TaskAsset){
        if(item !in draftFiles)return
        draftFiles=draftFiles-item
        item.camera?.delete()
    }
    fun clearComposer(){
        draftFiles.forEach{it.camera?.delete()}
        draftFiles=emptyList()
        chosenLabels=null
        chosenPerson=null
        draft=""
    }
    var initialTool:Int?=null
    var taskTool by mutableStateOf<RowTool?>(null)
    var pickedFilesReady by mutableStateOf(false)
    var quickPickerId:String?=null
    var fileGrid by mutableStateOf(false)
    var draft:String
        get()=draftField.text
        set(value){typeDraft(TextFieldValue(value,TextRange(value.length)))}
    var query by mutableStateOf("")
    val showClipSettings=mutableStateOf(false)
    var clipKind by mutableIntStateOf(0)
    // Undo state contains only row identities and versions, never clip text.
    var queuedClips by mutableStateOf<List<ClipItem>>(emptyList())
    var removingClips by mutableStateOf(false)
    var clipRemovalAt=0L
    var clipUndoSeconds by mutableIntStateOf(0)
    var heldUndo by mutableStateOf<List<ClipItem>?>(null)
    var clipRemovalError by mutableStateOf("")
    private val receivedFiles=FilePaneMemory()
    private val sentFiles=FilePaneMemory()
    val filePane get()=if(sentTab)sentFiles else receivedFiles
    var clipLimit by mutableIntStateOf(30)
        private set
    fun showMore(matched:Int){clipLimit=MoriEditor.page(clipLimit,matched,0)}
    fun filterClips(text:String=query,kind:Int=clipKind):Boolean{
        val next=text.take(200)
        if(next==query&&kind==clipKind)return false
        clipLimit=MoriEditor.page(clipLimit,0,1)
        query=next
        clipKind=kind
        return true
    }
    var sentTab by mutableStateOf(false)
    var transferOpens by mutableLongStateOf(0L)
        private set
    var fileArrival:FileArrival?=null
        private set

    fun openReceived(peer:String="",id:String="",at:Long=0L){
        sentTab=false
        receivedFiles.reset()
        fileArrival=if(peer.isNotBlank() && id.length in 1..128 && at>0)FileArrival(peer,id,false,at) else null
        transferOpens++
    }
    fun openSent(peer:String,id:String=""){
        sentTab=true
        sentFiles.reset()
        fileArrival=if(peer.isNotBlank()&&id.length in 1..128)FileArrival(peer,id,true)else null
        transferOpens++
    }
    fun consumeFileArrival(arrival:FileArrival){
        if(fileArrival===arrival)fileArrival=null
    }
    var sentNotice=0L
    var receivedNotice=0L
    val todos=LazyListState()
    val hideCompleted=mutableStateOf(false)
    val clips=LazyListState()

    var inlineTask by mutableStateOf<TaskDraft?>(null)
    var inlineText by mutableStateOf(TextFieldValue())
    private var open by mutableStateOf<TaskDraft?>(null)
    @Volatile private var initialEditor:TaskDraft?=null
    val deletionTarget:TaskDraft? get()=initialEditor?.takeIf{it.id==open?.id}
    fun edited():Boolean=open!=null && open!=initialEditor
    var bodyField by mutableStateOf(TextFieldValue())
        private set
    fun typeBody(id:String,field:TextFieldValue){
        val current=open?:return
        if(id!=current.id||field.text.length>8448||editorSaving.value||attachment!=null)return
        bodyField=field
        if(field.text!=current.text)open=current.copy(text=field.text)
    }
    fun endComposition(id:String){
        if(open?.id==id&&bodyField.composition!=null){
            bodyField=bodyField.copy(composition=null)
        }
    }
    var attachment by mutableStateOf<PendingAttachment?>(null)
    val editorError=mutableStateOf("")
    val editorSaving=mutableStateOf(false)
    val writingTask=mutableStateOf(false)
    var editor:TaskDraft?
        get()=open
        set(value){
            if(open?.id!=value?.id){
                initialEditor=value
                initialTool=null
                taskTool=null
                pickedFilesReady=false
                quickPickerId=null
                attachment?.photo?.delete()
                attachment=null
                // A camera file can pass from the picker to the composer.
                // Cancelling the next picker must not delete that earlier photo.
                open?.assets?.forEach{file->
                    if(!retainsPhoto(file.id))file.camera?.delete()
                }
                bodyField=when {
                    value==null->TextFieldValue()
                    value.sourceDraft==draft && value.text==draft->draftField.copy(composition=null)
                    else->TextFieldValue(value.text,TextRange(value.text.length))
                }
                editorError.value=""
                editorSaving.value=false
            }
            if(value!=null && value.text!=bodyField.text)bodyField=TextFieldValue(value.text,bodyField.selection)
            open=value
        }
    fun discardAttachment(){
        attachment?.photo?.delete()
        attachment=null
    }
    fun dispose(){
        discardPages()
        hideCompleted.value=false
        filesInTodo.clear()
        inlineTask=null
        inlineText=TextFieldValue()
        editor=null
        discardAttachment()
        clearComposer()
        otherDays.values.forEach{saved->saved.files.forEach{it.camera?.delete()}}
        otherDays.clear()
        query=""
        receivedFiles.reset()
        sentFiles.reset()
        fileArrival=null
        queuedClips=emptyList()
        heldUndo=null
        clipUndoSeconds=0
        clipRemovalError=""
        showClipSettings.value=false
    }
}
private val shortDate=DateTimeFormatter.ofPattern("MM-dd HH:mm")
internal fun stamp(time:Long)=Instant.ofEpochMilli(time).atZone(ZoneId.systemDefault()).format(shortDate)

internal suspend fun <T> HomeScope.guarded(work:()->T):T=withContext(Dispatchers.IO){
    ensureActive()
    synchronized(Bridge){
        checkCurrent()
        work()
    }
}
internal suspend fun attempt(error:(String)->Unit,work:suspend ()->Unit) {
    try{work()}catch(e:CancellationException){throw e}
    catch(_:Exception){error("内容已变化或暂时不可用，请重试。")}
}

@Composable internal fun ErrorLine(error:String){
    if(error.isNotEmpty()) Text(error,Modifier.padding(vertical=8.dp),color=MaterialTheme.colorScheme.error,fontSize=13.sp)
}
// Mount only during a pending read. A cache hit never starts an indicator,
// and navigating away cancels the delay along with this slot.
@Composable internal fun ListProgress(label:String,modifier:Modifier,overlay:Boolean=false){
    var visible by remember{mutableStateOf(false)}
    LaunchedEffect(Unit){delay(180);visible=true}
    Box(modifier.fillMaxWidth(),contentAlignment=Alignment.Center){
        if(visible){
            val indicator=Modifier.semantics{contentDescription=label}
            if(overlay)LinearProgressIndicator(
                modifier=indicator.fillMaxWidth().height(2.dp),
                trackColor=androidx.compose.ui.graphics.Color.Transparent
            ) else CircularProgressIndicator(modifier=indicator.size(20.dp),strokeWidth=2.dp)
        }
    }
}
@Composable internal fun EmptyLine(text:String,modifier:Modifier){
    Box(modifier.fillMaxWidth(),contentAlignment=Alignment.Center){
        Text(text,fontSize=14.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
@Composable internal fun NativeTodos(owner:HomeScope,memory:HomeMemory,home:HomeState,compact:Boolean,twoRows:Boolean,pane:WorkspaceSize){
    val context=LocalContext.current
    val scope=rememberCoroutineScope()
    val focus=LocalFocusManager.current
    val day=memory.day
    val today=memory.today
    val iso=day.toString()
    val scaledWidth=pane.textWidth
    val pages=memory.visiblePages
    val opened=remember(pages,iso){pages.tasks(iso,today)?.takeIf{owner.present(HomePage.Todo)}}
    var result by remember(iso,pages){mutableStateOf(opened?.view)}
    var readFailed by remember(iso,pages){mutableStateOf(false)}
    var retryRead by remember(iso,pages){mutableIntStateOf(0)}
    var error by remember(iso){mutableStateOf("")}
    var writing by memory.writingTask
    var pending by remember{mutableStateOf(false)}
    var copied by remember(iso){mutableStateOf<Pair<String,Long>?>(null)}
    LaunchedEffect(copied){if(copied!=null){delay(2000);copied=null}}
    var routine by remember(iso){mutableStateOf<String?>(null)}
    var assets by remember(iso,pages){mutableStateOf(opened?.assets.orEmpty())}
    var details by remember(iso,pages){mutableStateOf(opened?.details.orEmpty())}
    var datePicker by remember(iso){mutableStateOf(false)}
    var hideDone by memory.hideCompleted
    var justSaved by remember(owner){mutableStateOf<TodoDestination?>(null)}
    var located by remember(owner,iso){mutableStateOf<String?>(null)}
    LaunchedEffect(located){if(located!=null){delay(2100);located=null}}
    var counts by remember(iso,pages){mutableStateOf(opened?.counts?:(0 to 0))}
    var checklistView by remember(iso){mutableStateOf<Map<String,Boolean>>(emptyMap())}
    val groups=remember(result?.revision,iso,hideDone,checklistView){
        TaskGroups(result?.entries.orEmpty(),hideDone,checklistView)
    }
    LaunchedEffect(iso,pages,pending,retryRead){
        // The pending page observes this store itself. Resume the day only
        // after returning and reuse the current projection if still valid.
        if(pending)return@LaunchedEffect
        readFailed=false
        memory.parseDraft()
        attempt({readFailed=true}){
            val store=owner.guarded{Todos.get(owner.context,owner.peer)}
            store.changes.collectLatest{
                val cached=pages.tasks(iso,today)
                if(cached!=null&&cached.source.get()===store&&cached.view===result)return@collectLatest
                val (page,files,labels)=withContext(Dispatchers.IO){
                    store.nativeDay(iso)
                }
                if(owner.present(HomePage.Todo)&&owner.current()&&page.revision==store.revision){
                    if(checklistView.isNotEmpty()){
                        val previous=result?.entries.orEmpty().filter{it.depth==0}.associateBy{it.id}
                        val current=page.entries.filter{it.depth==0}.associateBy{it.id}
                        checklistView=checklistView.filterKeys{id->
                            val before=previous[id]
                            val next=current[id]
                            next!=null&&before!=null&&next.skipped==before.skipped&&!(next.done&&!before.done)
                        }
                    }
                    result=page;assets=files;details=labels;error=""
                    val summary=withContext(Dispatchers.Default){store.nativePending(today,"summary",0)}
                    if(owner.present(HomePage.Todo)&&owner.current()&&summary["revision"]==page.revision){
                        counts=(summary["overdue"] as? Int ?: 0) to (summary["dueToday"] as? Int ?: 0)
                        pages.retain(VisibleWorkspacePages.Tasks(store,today,page,files,labels,counts))
                    }
                }
            }
        }
    }
    suspend fun openItem(row:TodayTodo.Entry,card:Boolean=false,inline:Boolean=false,tool:RowTool?=null){
        val editor=owner.guarded{
            val snapshot=Todos.get(owner.context,owner.peer).snapshot()
            check(MoriToday.entry(snapshot,iso,row.key)?.version==row.version)
            if(row.kind=="routine"){
                check(!card&&!inline&&tool!=null)
                TaskDraft.routine(snapshot,row.id,day,row.ruleKey)
            }else TaskDraft.load(snapshot,row.id).let{if(card||inline)it.copy(card=true,assets=emptyList())else it}
        }
        if(owner.present(HomePage.Todo)&&owner.current()&&day==memory.day&&memory.editor==null&&memory.inlineTask==null){
            if(inline){
                memory.inlineTask=editor
                memory.inlineText=TextFieldValue(editor.text,TextRange(editor.text.length))
            }else{
                memory.editor=editor
                memory.taskTool=tool
                if(tool==RowTool.Attach)memory.initialTool=MoriEditor.PICK_FILES
            }
        }
    }
    LaunchedEffect(home.reminderInbox,owner){
        if(home.reminderInbox==owner.generation && owner.present(HomePage.Todo)){
            if(memory.inlineTask!=null || memory.editor!=null || writing){
                home.reminderInbox=null
                error="请先完成当前编辑，再查看提醒。"
            }else{
                pending=false
                datePicker=false
                focus.clearFocus()
            }
        }
    }
    LaunchedEffect(justSaved,groups,home.target,iso,pending,writing){
        val saved=justSaved?:return@LaunchedEffect
        if(saved.day!=iso||home.target!=null||pending||memory.editor!=null||!owner.present(HomePage.Todo)){
            justSaved=null
            return@LaunchedEffect
        }
        if(writing)return@LaunchedEffect
        val index=groups.rows.indexOfFirst{it.depth==0&&it.id==saved.id}
        if(index<0)return@LaunchedEffect  // The committed page can arrive after the save receipt.
        withFrameNanos{it}
        if(!memory.todos.isScrollInProgress&&owner.current()&&owner.present(HomePage.Todo)&&home.target==null){
            val bounds=memory.todos.layoutInfo
            val row=bounds.visibleItemsInfo.firstOrNull{it.key==groups.rows[index].key}
            if(row==null)memory.todos.scrollToItem(index)
            else{
                val delta=if(row.offset<bounds.viewportStartOffset)row.offset-bounds.viewportStartOffset
                    else (row.offset+row.size-bounds.viewportEndOffset).coerceAtLeast(0)
                        .coerceAtMost(row.offset-bounds.viewportStartOffset)
                if(delta!=0)memory.todos.scrollBy(delta.toFloat())
            }
            located=saved.id
        }
        justSaved=null
    }
    LaunchedEffect(home.target,iso,result,memory.editor==null,memory.attachment==null,writing,hideDone,pending){
        val target=home.target?:return@LaunchedEffect
        if(pending){pending=false;return@LaunchedEffect}
        if(memory.attachment!=null||writing||memory.editor!=null)return@LaunchedEffect
        if(!memory.canFollowTask(target)){
            error="请先完成当前编辑，再查看待办。"
            home.target=null
            return@LaunchedEffect
        }
        if(hideDone && iso==target.day && result?.entries?.any{it.depth==0&&it.id==target.id&&it.done}==true){
            hideDone=false
            return@LaunchedEffect
        }
        val rows=if(result==null)null else groups.rows
        val index=rows?.indexOfFirst{it.id==target.id&&it.depth==0}?:-1
        val action=MoriEditor.action(owner.current(),memory.editor!=null||writing,target.day==iso,
            rows!=null,index>=0,target.widget,target.routine)
        when(action){
            MoriEditor.WAIT->return@LaunchedEffect
            MoriEditor.CHANGE_DAY->{focus.clearFocus();memory.day=LocalDate.parse(target.day);return@LaunchedEffect}
            MoriEditor.MISSING->error="事项已更新或移除。"
            MoriEditor.LOCATE,MoriEditor.EDIT,MoriEditor.ROUTINE->{
                val row = checkNotNull(rows)[index]
                if(!target.widget && row.checksTotal>0 && !groups.open(row)) {
                    checklistView=checklistView+(row.id to true)
                }
                memory.todos.scrollToItem(index)
                if(home.target!=target||!owner.current())return@LaunchedEffect
                if(action==MoriEditor.LOCATE)located=target.id
                if(action==MoriEditor.ROUTINE)routine=target.id
                if(action==MoriEditor.EDIT)attempt({error=it}){openItem(row,card=true)}
            }
        }
        if(home.target==target)home.target=null
    }
    fun write(action:(TodoStore)->Unit,success:()->Unit={}){
        if(writing)return
        writing=true
        scope.launch(start=CoroutineStart.UNDISPATCHED){
            var committed=false
            try{attempt({error=it}){
                owner.guarded{
                    action(Todos.get(owner.context,owner.peer))
                    committed=true
                }
            }}finally{
                writing=false
                if(committed){
                    error=""
                    success()
                }
            }
        }
    }
    fun save(){
        val text=memory.draft
        if((text.isBlank()&&memory.draftFiles.isEmpty())||memory.draftField.composition!=null||
            !owner.current()||memory.editor!=null||writing)return
        val parsed=memory.quickTask()
        writing=true
        scope.launch(start=CoroutineStart.UNDISPATCHED){
            var saved=false
            try{
                withContext(Dispatchers.IO){
                    val job=currentCoroutineContext()
                    owner.persist(parsed){job.isActive}
                    saved=true
                }
            }catch(e:CancellationException){throw e}
            catch(e:Exception){
                error=when(e.message){
                    MoriEditor.LIMIT_MESSAGE,"未能读取照片，请重新拍照。","每项最多 6 个标签。"->e.message.orEmpty()
                    else->"保存未完成，请检查内容和附件。"
                }
            }finally{
                writing=false
                if(saved&&memory.day==day&&memory.draft==text&&memory.draftFiles==parsed.assets){
                    error=""
                    memory.clearComposer()
                    parsed.day?.let{memory.day=it}
                    if(owner.current()&&owner.present(HomePage.Todo)){
                        focus.clearFocus()
                        if(home.target==null)justSaved=TodoDestination(parsed.id,memory.day.toString())
                    }
                }
            }
        }
    }
    fun change(next:LocalDate){
        if(next.year !in 2000..2099||writing)return
        if(next==memory.day)return
        focus.clearFocus()
        memory.day=next
    }
    if(pending){
        PendingTasks(owner,memory,today,close={pending=false},select={entry->
        val target=entry["id"] as? String
        val date=entry["day"] as? String
        pending=false
        if(!date.isNullOrEmpty()){
            if(target!=null)home.target=TodoDestination(target,date)
            else change(LocalDate.parse(date))
        }else if(target!=null){
            scope.launch{attempt({error=it}){
                val task=owner.guarded{TaskDraft.load(Todos.get(owner.context,owner.peer).snapshot(),target)}
                if(owner.current()&&memory.editor==null)memory.editor=task
            }}
        }
    })
        return
    }
    val inlineTask=memory.inlineTask
    fun endInline(){
        memory.inlineTask=null
        memory.inlineText=TextFieldValue()
        focus.clearFocus()
    }
    var inlineConflict by remember(inlineTask?.id){mutableStateOf<TaskEditConflict?>(null)}
    fun saveInline(copy:Boolean=false){
        val active=inlineTask?:return
        val text=memory.inlineText
        if(writing||text.composition!=null||text.text.isBlank()||!owner.current()||memory.inlineTask!==active)return
        if(!copy&&text.text.trim()==active.text.trim()){endInline();return}
        val updated=active.copy(text=text.text)
        val next=if(copy)updated.separateCopy() else updated
        writing=true
        scope.launch(start=CoroutineStart.UNDISPATCHED){
            var saved=false
            try{
                owner.guarded{
                    Todos.get(owner.context,owner.peer).commit({owner.current()}){next.saveEditor(it,emptyList())}
                    saved=true
                }
            }catch(e:CancellationException){throw e}
            catch(e:TaskEditConflict){
                if(memory.inlineTask===active&&owner.current())inlineConflict=e
            }catch(_:Exception){
                if(memory.inlineTask===active)error="保存未完成，修改内容已保留。"
            }finally{
                writing=false
                if(saved&&memory.inlineTask===active){
                    error=""
                    endInline()
                }
            }
        }
    }
    inlineConflict?.let{cause->
        TaskEditConflictDialog(cause,keepEditing={inlineConflict=null},saveCopy={
            inlineConflict=null
            saveInline(true)
        })
    }
    var discardInline by remember(inlineTask?.id){mutableStateOf(false)}
    fun cancelInline(){
        if(writing||inlineTask==null)return
        if(memory.inlineText.text==inlineTask.text)endInline() else discardInline=true
    }
    androidx.activity.compose.BackHandler(inlineTask!=null&&!writing){cancelInline()}
    if(discardInline&&inlineTask!=null){
        AlertDialog(onDismissRequest={discardInline=false},title={Text("放弃这次修改？")},
            confirmButton={TextButton(onClick={discardInline=false;endInline()}){Text("放弃修改",color=MaterialTheme.colorScheme.error)}},
            dismissButton={TextButton(onClick={discardInline=false}){Text("继续编辑")}})
    }
    val colors=MaterialTheme.colorScheme
    val showToday=day!=today
    val tight=scaledWidth<if(showToday)450 else 370
    val low=pane.compact
    fun edit(tool:Int?=null){
        if(writing||memory.editor!=null||!owner.present(HomePage.Todo)||!owner.current())return
        if(memory.draftField.composition!=null)return
        memory.editor=if(tool==null)memory.detailsDraft()else memory.quickTask()
        memory.initialTool=tool
        memory.taskTool=if(tool==null)RowTool.Details else RowTool.Attach
    }
    val pageMargin=when{
        pane.width>=820->36.dp
        scaledWidth<330->14.dp
        else->20.dp
    }
    val density=androidx.compose.ui.platform.LocalDensity.current
    val infoHeight=with(density){slot(52.dp,38.dp)}
    val gutter=with(density){slot(pageMargin,3.dp)}
    val leading=with(density){slot(pageMargin+3.dp,4.dp)}
    val checkWidth=with(density){slot(pageMargin+7.dp,44.dp)}
    // Centre the first 24sp line against the 48dp controls. Longer notes
    // and their attachment rows grow below that baseline.
    val firstLineInset=with(density){((48.dp-24.sp.toDp())/2).coerceIn(4.dp,12.dp)}
    Column(Modifier.fillMaxSize().padding(horizontal=pageMargin)){
        val projection=result
        val rows=groups.rows
        val dates=remember(owner,iso,groups){TaskDateDrop()}
        val keyboard=WindowInsets.ime.getBottom(androidx.compose.ui.platform.LocalDensity.current)>0
        if(!keyboard){
            val canNavigate=!writing&&inlineTask==null
            Row(Modifier.fillMaxWidth().padding(top=if(low)0.dp else 12.dp,bottom=4.dp),verticalAlignment=Alignment.CenterVertically){
                Box(Modifier.weight(1f)){TaskDate(owner,day,today,projection?.revision,compact,datePicker,canNavigate,dates,{datePicker=it},::change,memory::hasDraftOn)}
                if(showToday)TaskToday(dates,today,canNavigate){change(today)}
                val overdue=counts.first>0
                val amount=counts.first+counts.second
                val pendingInk=if(overdue)colors.error else colors.onSurfaceVariant
                val tiny=scaledWidth<315
                Row(Modifier.clip(RoundedCornerShape(24.dp)).background(colors.surface)
                    .border(.75.dp,if(overdue)colors.error.copy(alpha=.32f)else colors.outlineVariant.copy(alpha=.58f),RoundedCornerShape(24.dp))
                    .clickable(enabled=canNavigate,role=Role.Button){pending=true}
                    .heightIn(min=40.dp).padding(horizontal=if(tight)7.dp else 10.dp,vertical=4.dp),
                    verticalAlignment=Alignment.CenterVertically){
                    if(!tiny){WorkspaceMark(Mark.Pending,Modifier.size(15.dp),pendingInk);Spacer(Modifier.width(8.dp))}
                    Text(if(tight)"未完成" else "未完成清单",fontWeight=FontWeight.Medium,fontSize=13.sp,maxLines=1)
                    if(amount>0){
                        Spacer(Modifier.width(5.dp))
                        Text(amount.toString(),fontSize=12.sp,lineHeight=16.8.sp,fontWeight=FontWeight.SemiBold,
                            color=pendingInk,modifier=Modifier.background(if(overdue)colors.error.copy(alpha=.13f)
                                else colors.surfaceContainer,RoundedCornerShape(20.dp)).padding(horizontal=5.5.dp,vertical=1.dp))
                    }
                }
                TaskTools(owner,home,canNavigate,openRoutines={routine=""}){id,targetDay->
                    if(owner.current()) home.target=TodoDestination(id,targetDay.toString())
                }
            }
            if(!low||projection!=null&&projection.completed>0) Row(Modifier.fillMaxWidth().heightIn(min=infoHeight),verticalAlignment=Alignment.CenterVertically){
                if(projection!=null){
                    TaskCount(projection)
                    CompletedToggle(projection.completed,hideDone,canNavigate){
                        val (index,offset)=groups.anchorAfterFilter(memory.todos.firstVisibleItemIndex,
                            memory.todos.firstVisibleItemScrollOffset)
                        hideDone=!hideDone
                        memory.todos.requestScrollToItem(index,offset)
                    }
                }
                Spacer(Modifier.weight(1f))
                if(!twoRows||scaledWidth>=340||projection?.completed==0)OfflineStatus()
            }
        }
        if(readFailed)Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
            Text("暂时无法更新待办",Modifier.weight(1f),fontSize=13.sp,color=colors.error)
            TextButton(enabled=!writing,onClick={readFailed=false;retryRead++}){Text("重试")}
        }else ErrorLine(error)
        if(inlineTask!=null&&projection!=null&&rows.none{it.id==inlineTask.id}){
            Surface(Modifier.fillMaxWidth(),shape=RoundedCornerShape(14.dp),color=colors.surface){
                Column(Modifier.padding(horizontal=14.dp,vertical=8.dp)){
                    Text("这条待办已移出当前列表",color=colors.onSurfaceVariant,fontSize=13.sp)
                    InlineContent(memory,writing,cancel={cancelInline()},save={saveInline()})
                }
            }
        }
        if(projection==null){
            if(readFailed)Spacer(Modifier.weight(1f))
            else ListProgress("正在读取待办",Modifier.weight(1f))
        }else if(rows.isEmpty())EmptyLine(when{
            hideDone&&projection.completed>0->"当天事项已全部完成"
            else->"当天暂无待办"
        },Modifier.weight(1f))
        else TaskList(Modifier.weight(1f),memory.todos,groups,
            enabled=!writing&&inlineTask==null&&memory.editor==null&&routine==null&&!pending&&!datePicker,
            dates=dates,
            canDate={row->!keyboard&&row.kind=="item"&&details[row.id]?.repeat.orEmpty() in setOf("","once")},
            onDate={row,date->
                if(owner.present(HomePage.Todo)&&owner.current()&&date!=day&&memory.day==day&&projection===result){
                    write({store->
                        store.commit({owner.current()&&memory.day==day}){state->
                            check(MoriToday.entry(state,iso,row.key)?.version==row.version)
                            TodoActions.reschedule(state,row.id,date.toString(),row.scheduleKey)
                        }
                    })
                }
            },
            onMove={ids->
                if(owner.current()&&projection===result&&memory.day==day){
                    write({store->
                        TodoActions.reorder(store,iso,ids,expected=projection.revision){
                            owner.current()&&memory.day==day
                        }
                    })
                }
            }){index,row->
                val toggle:()->Unit={
                    write({store->store.update{TodayTodo.apply(it,iso,row.key,!row.done,expectedVersion=row.version)}})
                }
                val open:()->Unit={
                    if(row.kind=="item"){
                        scope.launch{attempt({error=it}){openItem(row,inline=true)}}
                    }else if(row.kind=="routine"){routine=row.id}else if(row.canToggle)toggle()
                }
                val plain=row.depth==0
                val active=inlineTask?.takeIf{it.id==row.id&&row.kind=="item"&&plain}
                val attachments=if(plain)assets[row.id].orEmpty()else emptyList()
                val meta=if(plain)details[row.id] else null
                val hasDetails=meta!=null&&(meta.labels.isNotEmpty()||meta.person.isNotEmpty())
                val featured=active==null && row.formatting.isEmpty() && imageTask(attachments,row.text)
                val beside=active==null&&!featured&&inlineAssets(attachments,row.text,scaledWidth)
                val last=index==rows.lastIndex||rows[index+1].depth==0
                val corners=RoundedCornerShape(if(plain)14.dp else 0.dp,if(plain)14.dp else 0.dp,
                    if(last)14.dp else 0.dp,if(last)14.dp else 0.dp)
                val marked=located==row.id
                val gap=if(!last)0.dp else with(density){
                    // 54dp card plus 6dp gap. Leave variable-height content
                    // unconstrained, distributing rounding only in the gaps.
                    val base=(12+52+38+index*60).dp
                    val minHeight=maxOf(54.dp.roundToPx(),48.dp.roundToPx()+2*3.dp.roundToPx())
                    (slot(base,60.dp).roundToPx()-minHeight).coerceAtLeast(0).toDp()
                }
                val press=remember{androidx.compose.foundation.interaction.MutableInteractionSource()}
                // The gap belongs to the preceding card, as in the original
                // gesture target. Keep the ripple clipped to the paper itself.
                Surface(modifier=Modifier.padding(horizontal=gutter)
                    .clickable(interactionSource=press,indication=null,enabled=!writing&&inlineTask==null,
                        role=Role.Button,onClick=open).padding(bottom=gap),
                    shape=corners,color=when{
                        active!=null->colors.secondaryContainer
                        marked->colors.primary.copy(alpha=.11f).compositeOver(colors.surface)
                        else->colors.surface
                    },
                    border=if(plain&&last)BorderStroke(.75.dp,if(marked)colors.primary.copy(alpha=.4f) else if(active!=null)colors.primaryContainer.copy(alpha=.35f)
                        else colors.outlineVariant.copy(alpha=if(colors.background.red<.5f).75f else .52f))else null){
                    Column(Modifier.indication(press,ripple())){
                        Row(Modifier.fillMaxWidth().heightIn(min=54.dp)
                            .padding(start=leading+(row.depth*18).dp,end=2.dp,top=3.dp,bottom=3.dp),verticalAlignment=Alignment.Top){
                            TaskCompletion(row,checkWidth,!writing&&inlineTask==null,toggle)
                            Column(Modifier.weight(1f).padding(top=firstLineInset,bottom=8.dp)){
                                if(active!=null){
                                    InlineContent(memory,writing,cancel={cancelInline()},save={saveInline()})
                                }else if(!featured)TaskBody(row){url->
                                    if(!writing&&owner.current())scope.launch {
                                        attempt({error=it}){
                                            val active=owner.guarded{
                                                MoriToday.entry(Todos.get(owner.context,owner.peer).snapshot(),iso,row.key)
                                            }
                                            if(!owner.current()||memory.day!=day)return@attempt
                                            if(active==null||active.version!=row.version||active.formatting.none{it.url==url}){
                                                error="链接已变化，请刷新待办。"
                                                return@attempt
                                            }
                                            val intent=android.content.Intent(android.content.Intent.ACTION_VIEW,android.net.Uri.parse(url))
                                                .addCategory(android.content.Intent.CATEGORY_BROWSABLE)
                                            runCatching{context.startActivity(intent)}.onFailure{error="无法打开此链接。"}
                                        }
                                    }
                                }
                                if(!beside&&attachments.isNotEmpty()){
                                    AttachmentChips(owner,memory.filesInTodo,attachments,!writing&&inlineTask==null,featured=featured)
                                }
                                if(plain&&active==null){
                                    if(meta!=null&&hasDetails){
                                        FlowRow(Modifier.padding(top=4.dp).clickable(enabled=!writing&&inlineTask==null,
                                            role=Role.Button,onClickLabel="编辑标签与关联人"){
                                            scope.launch{attempt({error=it}){openItem(row,tool=RowTool.Details)}}
                                        },horizontalArrangement=Arrangement.spacedBy(6.dp),
                                            verticalArrangement=Arrangement.spacedBy(4.dp)){
                                            for(tag in meta.labels)TaskTag(tag)
                                            if(meta.person.isNotEmpty())Text("关联人 · "+meta.person,
                                                Modifier.padding(vertical=4.dp),fontSize=13.sp,color=colors.onSurfaceVariant)
                                        }
                                    }
                                    if(meta!=null&&meta.routine.isNotEmpty()){
                                        Row(Modifier.padding(top=3.dp).clickable(enabled=!writing&&inlineTask==null,role=Role.Button,
                                            onClickLabel="安排时间"){
                                            scope.launch{attempt({error=it}){openItem(row,tool=RowTool.Schedule)}}
                                        }.heightIn(min=24.dp),verticalAlignment=Alignment.CenterVertically){
                                            WorkspaceMark(Mark.Repeat,Modifier.size(12.dp),colors.onSurfaceVariant)
                                            Spacer(Modifier.width(4.dp))
                                            val time=if(meta.minute<0)""else" · %02d:%02d".format(meta.minute/60,meta.minute%60)
                                            Text(meta.routine+time,fontSize=12.sp,color=colors.onSurfaceVariant)
                                        }
                                    }else if(row.due!=null){
                                        val rule=TaskDraft.rules.indexOf(meta?.repeat.orEmpty())
                                        val whenDue=stamp(row.due).takeLast(5)+if(rule>0)" · "+TaskDraft.ruleNames[rule]else""
                                        val corner=RoundedCornerShape(20.dp)
                                        Row(Modifier.padding(top=4.dp).clip(corner).background(colors.secondaryContainer)
                                            .border(1.dp,colors.primaryContainer.copy(alpha=.22f),corner)
                                            .clickable(enabled=!writing&&inlineTask==null,role=Role.Button,onClickLabel="更改提醒时间"){
                                                scope.launch{attempt({error=it}){openItem(row,tool=RowTool.Schedule)}}
                                            }.padding(horizontal=8.dp,vertical=3.dp),verticalAlignment=Alignment.CenterVertically){
                                            WorkspaceMark(Mark.Time,Modifier.size(12.dp),colors.primary)
                                            Spacer(Modifier.width(4.dp))
                                            Text(whenDue,fontSize=12.sp,color=colors.primary,fontWeight=FontWeight.SemiBold)
                                        }
                                    }
                                }
                            }
                            if(beside)AttachmentChips(owner,memory.filesInTodo,attachments,!writing&&inlineTask==null,inline=true)
                            if(plain&&(row.kind=="item"||row.kind=="routine")){
                                TaskActionMenu(!writing&&inlineTask==null,copied?.first==row.key,hasDetails,
                                    row.due!=null||!meta?.routine.isNullOrEmpty(),featured){tool->
                                    scope.launch{attempt({error=it}){
                                        if(tool==RowTool.Copy){
                                            val current=owner.guarded{
                                                MoriToday.entry(Todos.get(owner.context,owner.peer).snapshot(),iso,row.key)
                                            }
                                            if(!owner.present(HomePage.Todo)||memory.day!=day)return@attempt
                                            check(current!=null&&current.version==row.version)
                                            owner.copyText(current.text,false)
                                            copied=row.key to android.os.SystemClock.elapsedRealtime()
                                        }else openItem(row,tool=tool)
                                    }}
                                }
                            }
                            if(plain&&(row.kind=="item"||groups.parents.size>1))Box(Modifier.size(20.dp,48.dp),
                                contentAlignment=Alignment.Center){
                                WorkspaceMark(Mark.Grip,Modifier.size(15.dp),colors.onSurfaceVariant.copy(alpha=.38f))
                            }
                        }
                        if(plain&&row.checksTotal>0)TaskCheckToggle(row,groups.open(row)){
                            checklistView=checklistView+(row.id to !groups.open(row))
                        }
                        if(!last)HorizontalDivider(Modifier.padding(start=52.dp),thickness=.5.dp,color=MaterialTheme.colorScheme.outlineVariant)
                    }
                }
        }
        if(inlineTask==null)Surface(Modifier.fillMaxWidth().padding(vertical=if(low||keyboard)5.dp else 16.dp)
            .layout{measurable,bounds->
                // Leave part of the task list reachable even for multiline
                // drafts with photos and a visible IME.
                val ratio=when{low->.5f;keyboard->.65f;else->.4f}
                val limit=if(bounds.hasBoundedHeight)(bounds.maxHeight*ratio).toInt()
                    .coerceAtLeast(minOf(100.dp.roundToPx(),bounds.maxHeight))
                    .coerceAtLeast(bounds.minHeight)else bounds.maxHeight
                val child=measurable.measure(bounds.copy(maxHeight=limit))
                layout(child.width,child.height){child.place(0,0)}
            }.paperShadow(colors.surface,18.dp,editor=true),
            shape=RoundedCornerShape(18.dp),color=colors.surface,
            border=BorderStroke(1.dp,colors.outlineVariant.copy(alpha=.65f))){
            val actionStart=pageMargin+17.dp
            val tools:@Composable RowScope.()->Unit={
                WorkspaceAction(Mark.Clip,"插入文件",!writing,colors.onSurface,actionStart){edit(MoriEditor.PICK_FILES)}
                WorkspaceAction(Mark.Camera,"拍照",!writing,colors.onSurface,actionStart+44.dp){edit(MoriEditor.TAKE_PHOTO)}
                WorkspaceAction(Mark.Label,"标签与关联人",!writing,
                    if(memory.draftLabels.isNotEmpty()||memory.draftPerson.isNotEmpty())colors.primary else colors.onSurfaceVariant,
                    actionStart+88.dp){edit()}
                Spacer(Modifier.weight(1f))
                Button(onClick=::save,enabled=!writing&&memory.draftField.composition==null&&(memory.draft.isNotBlank()||memory.draftFiles.isNotEmpty()),
                    modifier=Modifier.defaultMinSize(minWidth=1.dp).height(40.dp),
                    colors=ButtonDefaults.buttonColors(containerColor=colors.primaryContainer,contentColor=colors.onPrimaryContainer,
                        disabledContainerColor=colors.surfaceContainer.copy(alpha=.62f),disabledContentColor=colors.onSurfaceVariant.copy(alpha=.58f)),
                    contentPadding=PaddingValues(horizontal=16.dp)){
                    Text(if(writing)"保存中…" else "保存",fontSize=13.sp,fontWeight=FontWeight.SemiBold,maxLines=1)
                }
            }
            Column(Modifier.verticalScroll(rememberScrollState()).padding(
                start=with(density){slot(pageMargin,17.dp)},end=11.dp,top=9.dp,bottom=8.75.dp)){
                BasicTextField(memory.draftField,{value->if(memory.day==day)memory.typeDraft(value)},
                    enabled=!writing,maxLines=if(low)2 else 3,
                    modifier=Modifier.fillMaxWidth().heightIn(min=36.dp).padding(vertical=6.dp)
                        .semantics{contentDescription="添加待办"}
                        .onPreviewKeyEvent{event->
                            if(event.type==KeyEventType.KeyDown&&event.key==Key.Enter&&(event.isCtrlPressed||event.isMetaPressed)){
                                save()
                                true
                            }else false
                        },
                    textStyle=MaterialTheme.typography.bodyLarge.copy(color=colors.onSurface,fontSize=16.sp,lineHeight=24.sp),
                    cursorBrush=SolidColor(colors.primaryContainer),
                    keyboardOptions=KeyboardOptions(imeAction=ImeAction.Default),
                    decorationBox={input->Box(contentAlignment=Alignment.CenterStart){
                        if(memory.draft.isEmpty())Text("添加待办",color=colors.onSurfaceVariant,fontSize=16.sp,lineHeight=24.sp)
                        input()
                    }})
                val match=memory.match
                if(memory.draftField.composition==null&&(!match?.badge.isNullOrEmpty()||
                    memory.draftLabels.isNotEmpty()||memory.draftPerson.isNotEmpty())){
                    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(8.dp)){
                        if(match!=null&&match.badge.isNotEmpty()){
                            Row(Modifier.background(colors.secondaryContainer,RoundedCornerShape(9.dp))
                                .clickable(enabled=!writing,role=Role.Button,onClickLabel="取消识别时间"){memory.parseDraft(true)}
                                .padding(horizontal=10.dp,vertical=7.dp),verticalAlignment=Alignment.CenterVertically,
                                horizontalArrangement=Arrangement.spacedBy(6.dp)){
                                Text(match.badge,fontSize=13.sp,color=colors.primary,fontWeight=FontWeight.Medium)
                                MoriGlyph("close",Modifier.size(13.dp),colors.primary)
                            }
                        }
                        memory.draftLabels.forEach{TaskTag(it)}
                        if(memory.draftPerson.isNotEmpty())Text("关联人 · "+memory.draftPerson,fontSize=13.sp,color=colors.onSurfaceVariant)
                    }
                }
                if(memory.draftFiles.isNotEmpty())ComposerAttachments(owner,memory,!writing)
                Spacer(Modifier.height(6.dp))
                Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically,content=tools)
            }
        }
    }
    routine?.let{id->Routines(owner,day,id){routine=null}}

}

internal fun HomeScope.copyText(value:String,secret:Boolean){
    checkCurrent()
    val data=ClipData.newPlainText("Mori",value)
    if(secret)data.description.extras=PersistableBundle().apply{putBoolean("android.content.extra.IS_SENSITIVE",true)}
    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(data)
}


@Composable internal fun NativeMessages(owner:HomeScope){
    val items by CodexMessages.items.collectAsState()
    val rows=items.filter{it.peer==owner.peer}
    if(rows.isEmpty()){EmptyLine("暂无电脑消息",Modifier.fillMaxSize());return}
    LazyColumn(Modifier.fillMaxSize(),contentPadding=PaddingValues(16.dp),verticalArrangement=Arrangement.spacedBy(10.dp)){
        items(rows,key={it.id}){message->
            Surface(modifier=listPlacement(keepExit=false),shape=RoundedCornerShape(14.dp)){
                Column(Modifier.fillMaxWidth().padding(16.dp)){
                    Text(message.title.ifBlank{CodexMessages.title(message.type)},fontWeight=FontWeight.SemiBold)
                    if(message.body.isNotEmpty())Text(message.body,Modifier.padding(top=6.dp),fontSize=14.sp)
                    Row(verticalAlignment=Alignment.CenterVertically){
                        Text(stamp(message.at),Modifier.weight(1f),fontSize=12.sp,color=MaterialTheme.colorScheme.onSurfaceVariant)
                        TextButton(onClick={if(owner.current())owner.copyText(message.body.ifBlank{message.title},false)}){Text("复制")}
                        TextButton(onClick={if(owner.current())CodexMessages.remove(owner.context,message.id)}){Text("移除")}
                    }
                }
            }
        }
    }
}
