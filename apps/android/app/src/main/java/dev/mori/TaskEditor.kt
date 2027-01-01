package dev.mori

import androidx.activity.compose.BackHandler
import android.content.Intent
import android.net.Uri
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

import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.FileProvider
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.File

internal fun HomeScope.attachmentUri(asset:TaskAsset):Uri {
    checkCurrent()
    if(asset.uri!=null)return asset.uri
    val store=Todos.get(context,peer)
    val row=checkNotNull(store.attachment(asset.id,asset.sha))
    check(store.has(row))
    return FileProvider.getUriForFile(context,context.packageName+".files",store.blob(row.id),asset.name)
}

@Composable internal fun TaskAttachment(owner:HomeScope,asset:TaskAsset,onRemove:(()->Unit)?=null){
    val c=LocalContext.current
    val source by produceState<Uri?>(null,asset,owner){
        value=withContext(Dispatchers.IO){runCatching{owner.attachmentUri(asset)}.getOrNull()}
    }
    fun open(share:Boolean)=owner.openAttachment(c,asset,share)
    Row(Modifier.fillMaxWidth().clickable{open(false)}.padding(vertical=4.dp),
        verticalAlignment=Alignment.CenterVertically,horizontalArrangement=Arrangement.spacedBy(8.dp)){
        FileArtwork(asset.name,source?.toString(),asset.size,Modifier.size(60.dp))
        Column(Modifier.weight(1f)){
            Text(asset.name,fontSize=14.sp,maxLines=2,overflow=TextOverflow.Ellipsis)
            Text(if(source==null)"等待同步"else fileSize(asset.size),color=MaterialTheme.colorScheme.onSurfaceVariant,fontSize=12.sp)
        }
        if(onRemove!=null){
            if(source!=null)TextButton(onClick={open(true)}){Text("分享")}
            MoriToolbarButton("移除附件",onClick=onRemove){MoriGlyph("close")}
        }
    }
}

@Composable private fun DeleteTaskSummary(task:TaskDraft,scope:String){
    Column(verticalArrangement=Arrangement.spacedBy(8.dp)){
        if(task.text.isNotBlank()) Text(task.text.trim(),fontWeight=FontWeight.Medium,maxLines=2,
            overflow=TextOverflow.Ellipsis)
        Text(scope)
    }
}

/** Metadata is advisory. The Rust stream enforces the same byte budget
 * again on save, including for providers that report an unknown length. */
private suspend fun HomeScope.inspectAttachments(draft:TaskDraft,pending:PendingAttachment):List<TaskAsset>{
    val all=pending.uris.distinct().filter{it.scheme=="content"&&draft.assets.none{a->a.uri==it}}
    val fresh=draft.assets.filter{it.uri!=null}
    require(all.size+fresh.size<=8){"一次最多添加 8 个附件。"}
    var total=fresh.sumOf{it.size}
    return all.mapIndexed{index,uri->
        currentCoroutineContext().ensureActive()
        if(!current())throw CancellationException("stale_picker")
        val photo=pending.photo
        var name=if(photo!=null)"待办照片.jpg" else "附件"
        var bytes=photo?.length()?:0L
        if(photo==null){
            context.contentResolver.query(uri,arrayOf(OpenableColumns.DISPLAY_NAME,OpenableColumns.SIZE),null,null,null)?.use{
                if(it.moveToFirst()){
                    val title=it.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    val size=it.getColumnIndex(OpenableColumns.SIZE)
                    if(title>=0&&!it.isNull(title))name=it.getString(title)?.takeIf{n->n.isNotBlank()}?:name
                    if(size>=0&&!it.isNull(size))bytes=it.getLong(size).coerceAtLeast(0)
                }
            }
        }
        require(name.length<=240&&!name.contains('\u0000'))
        require(bytes<=MoriEditor.room(fresh.size+index,total,Long.MAX_VALUE)){MoriEditor.LIMIT_MESSAGE}
        total+=bytes
        TaskAsset(taskId(),name,size=bytes,uri=uri,camera=photo)
    }
}

@Composable internal fun TaskEditConflictDialog(
    cause:TaskEditConflict,
    hasNewFiles:Boolean=false,
    keepEditing:()->Unit,
    saveCopy:()->Unit
) {
    val changes=cause.differences
    val colors=MaterialTheme.colorScheme
    val title=when{
        cause.removed->"这条待办已被删除"
        changes.size==1->"待办"+changes.first().field+"有改动"
        else->"待办有多处改动"
    }
    AlertDialog(
        onDismissRequest=keepEditing,
        title={Text(title,fontSize=19.sp,fontWeight=FontWeight.SemiBold)},
        containerColor=colors.surface,shape=RoundedCornerShape(19.dp),
        text={
            Column(Modifier.verticalScroll(rememberScrollState()),verticalArrangement=Arrangement.spacedBy(12.dp)){
                if(changes.isNotEmpty()){
                    Surface(shape=RoundedCornerShape(12.dp),color=colors.surfaceContainer){
                        Column(Modifier.fillMaxWidth().padding(horizontal=12.dp)){
                            for(synced in listOf(false,true)){
                                if(synced)HorizontalDivider(color=colors.outlineVariant)
                                Column(Modifier.padding(vertical=10.dp),verticalArrangement=Arrangement.spacedBy(4.dp)){
                                    Text(if(synced)"已同步"else"我的修改",fontSize=12.sp,fontWeight=FontWeight.Medium,
                                        color=if(synced)colors.onSurfaceVariant else colors.primary)
                                    changes.forEach{change->
                                        val content=if(synced)change.synced else change.local
                                        Text(if(changes.size==1)content else change.field+"  "+content,
                                            fontSize=14.sp,lineHeight=20.sp,color=colors.onSurface)
                                    }
                                }
                            }
                        }
                    }
                }
                val source=if(cause.removed)"原待办和附件不会恢复。"else "原待办和附件不变。"
                Text((if(hasNewFiles)"另存会保留本机修改和新增附件。" else "可将本机修改另存为新待办。")+source,
                    fontSize=13.sp,lineHeight=19.sp,color=colors.onSurfaceVariant)
            }
        },
        confirmButton={Button(onClick=saveCopy){Text("另存为新待办")}},
        dismissButton={TextButton(onClick=keepEditing){Text("继续编辑")}}
    )
}

/** Kept above the visibility gate: a system picker pauses this activity before
 * returning its result. Only a still-current draft can claim those URIs. */
@Composable internal fun TaskEditor(owner:HomeScope,memory:HomeMemory,visible:Boolean){
    val draft=memory.editor?:return
    val c=LocalContext.current
    val scope=rememberCoroutineScope()
    var failure by memory.editorError
    var saving by memory.editorSaving
    var confirm by remember(draft.id){mutableStateOf(false)}
    var discard by remember(draft.id){mutableStateOf(false)}
    var conflict by remember(draft.id){mutableStateOf<Pair<TaskEditConflict,TaskDraft>?>(null)}
    var removing by remember(draft.id){mutableStateOf<TaskAsset?>(null)}
    var picker by remember(draft.id){mutableStateOf("")}
    val request=memory.attachment
    val enabled=!saving&&request==null
    fun ownsDraft()=owner.active&&owner.generation==Bridge.presentationGeneration.get()&&
        owner.peer==RememberedComputers.active.value&&memory.editor?.id==draft.id
    fun update(value:TaskDraft){
        if(!saving&&ownsDraft())memory.editor=value
    }
    // Register even while hidden. A picker can return after a configuration
    // change, before the recreated activity becomes visible.
    fun result(event:Int,ok:Boolean,uris:List<Uri> = emptyList()){
        val before=memory.attachment?:return
        val next=MoriEditor.transition(before.stage,event,ownsDraft(),false,ok)
        when(next){
            MoriEditor.IDLE->{
                memory.discardAttachment()
                val quick=memory.quickPickerId==draft.id
                memory.quickPickerId=null
                if(quick && !ok && ownsDraft() && (event==MoriEditor.FILE_RESULT || event==MoriEditor.PHOTO_RESULT)){
                    // Canceling a picker opened from the composer goes straight
                    // back to that draft. An editor-opened picker stays in it.
                    memory.editor=null
                }else if(event==MoriEditor.GRANTED)failure="需要相机权限才能拍照，仍可从文件中选择图片。"
            }
            MoriEditor.READY->memory.attachment=PendingAttachment(next)
            MoriEditor.INSPECT->{
                memory.quickPickerId=null
                memory.attachment=PendingAttachment(next,before.photo,uris)
            }
        }
    }
    val documents=rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()){
        result(MoriEditor.FILE_RESULT,it.isNotEmpty(),it)
    }
    val takePhoto=rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()){success->
        val file=memory.attachment?.takeIf{it.stage==MoriEditor.CAMERA}?.photo
        if(file!=null&&ownsDraft()){
            val uri=runCatching{FileProvider.getUriForFile(c,c.packageName+".files",file)}.getOrNull()
            if(uri!=null)runCatching{c.revokeUriPermission(uri,Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)}
            if(success&&uri!=null&&file.length()>0)result(MoriEditor.PHOTO_RESULT,true,listOf(uri))
            else{
                if(success)memory.quickPickerId=null
                result(MoriEditor.PHOTO_RESULT,false)
                if(success)failure="未能读取照片，请重新拍照。"
            }
        }
    }
    val requestCamera=rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()){
        result(MoriEditor.GRANTED,it)
    }
    if(!visible)return
    DisposableEffect(memory,draft.id){onDispose{memory.endComposition(draft.id)}}
    fun startPicker(event:Int){
        if(saving||!ownsDraft()||!owner.current())return
        val permission=android.Manifest.permission.CAMERA
        val granted=c.checkSelfPermission(permission)==android.content.pm.PackageManager.PERMISSION_GRANTED
        val stage=MoriEditor.transition(memory.attachment?.stage?:MoriEditor.IDLE,event,true,visible,granted)
        if(stage<0)return
        failure=""
        try{
            when(stage){
                MoriEditor.PERMISSION->{
                    memory.attachment=PendingAttachment(stage)
                    requestCamera.launch(permission)
                }
                MoriEditor.DOCUMENTS->{
                    memory.attachment=PendingAttachment(stage)
                    documents.launch(arrayOf("*/*"))
                }
                MoriEditor.CAMERA->{
                    val directory=File(c.cacheDir,"todo-camera")
                    check(directory.isDirectory||directory.mkdirs())
                    val file=File.createTempFile("capture-",".jpg",directory)
                    memory.attachment=PendingAttachment(stage,file)
                    takePhoto.launch(FileProvider.getUriForFile(c,c.packageName+".files",file))
                }
                else->{memory.discardAttachment();failure="需要相机权限才能拍照。"}
            }
        }catch(_:Exception){
            memory.quickPickerId=null
            memory.discardAttachment()
            failure=if(event==MoriEditor.PICK_FILES)"无法打开文件选择器。" else "无法打开相机。"
        }
    }
    // Consume once, before a picker can pause and recreate the activity.
    LaunchedEffect(draft.id){
        val tool=memory.initialTool?:return@LaunchedEffect
        memory.initialTool=null
        if(ownsDraft()&&owner.current())when(tool){
            MoriEditor.PICK_FILES,MoriEditor.TAKE_PHOTO->{
                memory.quickPickerId=draft.id
                startPicker(tool)
            }
        }
    }
    LaunchedEffect(request){
        if(request==null||memory.attachment!==request||!ownsDraft())return@LaunchedEffect
        if(request.stage==MoriEditor.READY)startPicker(MoriEditor.RESUME)
        if(request.stage!=MoriEditor.INSPECT)return@LaunchedEffect
        try{
            val next=withContext(Dispatchers.IO){owner.inspectAttachments(draft,request)}
            ensureActive()
            if(memory.attachment!==request||!ownsDraft())return@LaunchedEffect
            if(next.isNotEmpty()){
                update(draft.copy(assets=draft.assets+next))
                memory.attachment=null // draft now owns any camera file
                memory.pickedFilesReady=true
            }else{
                memory.discardAttachment()
                if(memory.taskTool==RowTool.Attach)memory.editor=null
            }
        }catch(e:CancellationException){
            // Another composition can resume this exact pending selection.
            throw e
        }catch(e:Exception){
            if(memory.attachment===request&&ownsDraft()){
                memory.discardAttachment()
                failure=when(e.message){
                    MoriEditor.LIMIT_MESSAGE,"一次最多添加 8 个附件。"->e.message.orEmpty()
                    else->"无法读取附件，请重新选择。"
                }
            }
        }
    }
    val tool=memory.taskTool
    fun commit(delete:Boolean,value:TaskDraft=draft){
        if(memory.editorSaving.value||memory.attachment!=null||!owner.current()||!ownsDraft()||(!delete&&memory.bodyField.composition!=null))return
        val ready=value
        var submitted=ready
        val composeDetails=tool==RowTool.Details&&draft.version==null&&draft.sourceDraft!=null
        saving=true
        scope.launch(start=CoroutineStart.UNDISPATCHED){
            var committed=false
            try{
                if(composeDetails){
                    val options=if(ready.labelInput.isBlank()) emptyList()
                        else owner.guarded { Todos.get(c,owner.peer).labelChoices() }
                    if(!ownsDraft()||!owner.current())return@launch
                    memory.takeDetails(ready.acceptLabelInput(options))
                    committed=true
                }else withContext(Dispatchers.IO){
                    val job=currentCoroutineContext()
                    if(delete)synchronized(Bridge){
                        job.ensureActive()
                        owner.checkCurrent()
                        Todos.get(owner.context,owner.peer).commit({job.isActive&&owner.current()},draft::deleteFrom)
                    }else{
                        val input=if(ready.labelInput.isBlank()) ready else {
                            val existing=owner.guarded { Todos.get(c,owner.peer).labelChoices() }
                            ready.acceptLabelInput(existing)
                        }
                        submitted=input
                        owner.persist(input){job.isActive}
                    }
                    committed=true
                }
            }catch(e:CancellationException){throw e}
            catch(e:TaskEditConflict){
                if(ownsDraft()){
                    if(!delete && (submitted.text.isNotBlank()||submitted.assets.any{it.uri!=null})){
                        if(tool==RowTool.Attach)memory.taskTool=null
                        conflict=e to submitted
                    }else failure=if(e.removed)"待办已被删除。" else "另一端已修改，请重新打开。"
                }
            }
            catch(e:Exception){
                if(memory.editor?.id==draft.id)failure=when(e.message){
                    "待办已更新，请重新打开。",MoriEditor.LIMIT_MESSAGE,"未能读取照片，请重新拍照。",
                    "每项最多 6 个标签。","每个标签最多 24 个字符。","请输入标签名。","重复提醒需要先设置时间。","标签或关联人格式有误。每项最多 6 个标签，标签最多 24 字，姓名最多 80 字。"->e.message.orEmpty()
                    else->"保存未完成，请检查内容和附件。"
                }
            }finally{
                if(memory.editor?.id==draft.id){
                    saving=false
                    if(committed){
                        if(tool==null&&!delete&&draft.sourceDraft==memory.draft)memory.clearComposer()
                        if(tool==null&&!delete&&!draft.card&&(draft.version!=null||draft.sourceDraft!=null))
                            value.day?.let{memory.day=it}
                        memory.editor=null
                    }
                }
            }
        }
    }
    val compare:@Composable ()->Unit={
        conflict?.let{(cause,input)->
            TaskEditConflictDialog(cause,input.assets.any{it.uri!=null},keepEditing={conflict=null},saveCopy={
                conflict=null
                commit(false,input.separateCopy())
            })
        }
    }
    fun closeTool(){if(enabled&&ownsDraft())memory.editor=null}
    when(tool){
        RowTool.Details->{
            TaskDetailsDialog(owner,draft,enabled,failure,::update,::closeTool){commit(false)}
            compare()
            return
        }
        RowTool.Schedule->{
            TaskTimeDialog(draft,enabled,failure,::closeTool){next->commit(false,next)}
            compare()
            return
        }
        RowTool.Delete->{
            val kind=when{
                draft.routineKey!=null->MoriEditor.REMOVE_OCCURRENCE
                (memory.deletionTarget?:draft).assets.isNotEmpty()->MoriEditor.REMOVE_WITH_FILES
                else->MoriEditor.REMOVE_TASK
            }
            AlertDialog(onDismissRequest=::closeTool,title={Text(if(draft.routineKey!=null)"删除当天待办？"else"删除待办？")},
                text={Column{
                    DeleteTaskSummary(memory.deletionTarget?:draft,owner.deletionNotice(kind))
                    ErrorLine(failure)
                }},
                confirmButton={Button(enabled=enabled,onClick={commit(true)},
                    colors=ButtonDefaults.buttonColors(containerColor=MaterialTheme.colorScheme.error)){Text("删除")}},
                dismissButton={TextButton(enabled=enabled,onClick=::closeTool){Text("取消")}})
            return
        }
        RowTool.Attach->{
            // A quick attachment belongs to the draft until Save. An attachment
            // chosen for an existing row goes directly into that versioned row.
            val ready=memory.pickedFilesReady
            LaunchedEffect(draft.id,request,ready){
                if(request!=null||memory.attachment!=null||memory.initialTool!=null||saving||
                    !ready||failure.isNotEmpty()||!ownsDraft()||!owner.current())return@LaunchedEffect
                if(draft.version==null){
                    memory.takeFiles(draft)
                    memory.editor=null
                }else commit(false)
            }
            if(failure.isNotEmpty()){
                AlertDialog(onDismissRequest=::closeTool,title={Text("添加附件")},text={Text(failure)},
                    confirmButton={TextButton(enabled=enabled,onClick=::closeTool){Text("关闭")}})
            }else if(saving||request?.stage==MoriEditor.INSPECT){
                Dialog(onDismissRequest={}){CircularProgressIndicator()}
            }
            return
        }
        else->Unit
    }
    fun closeEditor(){
        if(!enabled||!ownsDraft())return
        if(memory.edited())discard=true else memory.editor=null
    }
    val guard:@Composable ()->Unit={
        if(discard){
            AlertDialog(onDismissRequest={discard=false},title={Text("放弃这次修改？")},
                confirmButton={TextButton(onClick={
                    discard=false
                    if(ownsDraft()&&!memory.editorSaving.value)memory.editor=null
                }){Text("放弃修改",color=MaterialTheme.colorScheme.error)}},
                dismissButton={TextButton(onClick={discard=false}){Text("继续编辑")}})
        }
        compare()
    }
    if(draft.card){
        WidgetEditor(draft.text,saving,failure,{update(draft.copy(text=it))},::closeEditor,{commit(false)})
        guard()
        return
    }
    val pick: @Composable ()->Unit = {
        if(picker.isNotEmpty())key(draft.id,picker){
            val day=draft.day?:LocalDate.now()
            val minute=draft.minute.takeIf{it>=0}?:540
            TaskSchedulePicker(picker=="date",day,minute,close={picker=""}) {date,time->
                if(enabled&&ownsDraft()){
                    update(draft.copy(day=date,minute=time?:draft.minute))
                }
                picker=""
            }
        }
    }
    Dialog(onDismissRequest=::closeEditor,properties=DialogProperties(usePlatformDefaultWidth=false)){
        Surface(Modifier.padding(14.dp).widthIn(max=520.dp).fillMaxWidth().imePadding(),
            shape=RoundedCornerShape(20.dp),color=MaterialTheme.colorScheme.surface){
            Column(Modifier.padding(16.dp)){
                Row(Modifier.fillMaxWidth(),verticalAlignment=Alignment.CenterVertically){
                    Text(if(draft.version==null)"新建待办"else"编辑待办",Modifier.weight(1f),fontSize=18.sp,fontWeight=FontWeight.SemiBold)
                    if(draft.version!=null)TextButton(enabled=enabled,onClick={confirm=true}){Text("删除",color=MaterialTheme.colorScheme.error)}
                    MoriToolbarButton("关闭",enabled=enabled,onClick=::closeEditor){MoriGlyph("close")}
                }
                Column(Modifier.weight(1f,false).verticalScroll(rememberScrollState()),verticalArrangement=Arrangement.spacedBy(8.dp)){
                    OutlinedTextField(memory.bodyField,{if(ownsDraft())memory.typeBody(draft.id,it)},
                        enabled=enabled,modifier=Modifier.fillMaxWidth(),minLines=2,maxLines=7,
                        colors=workspaceFieldColors(),shape=RoundedCornerShape(12.dp),label={Text("待办内容")})
                    Row(Modifier.horizontalScroll(rememberScrollState())){
                        TextButton(enabled=enabled,onClick={picker="date"}){Text(draft.day?.toString()?:"安排日期")}
                        TextButton(enabled=enabled,onClick={picker="time"}){
                            Text(if(draft.minute<0)"设置提醒时间"else "%02d:%02d".format(draft.minute/60,draft.minute%60))
                        }
                        if(draft.minute>=0)TextButton(enabled=enabled,onClick={update(draft.copy(minute=-1,repeat=0))}){Text("取消提醒")}
                    }
                    if(draft.minute>=0)WorkspaceFilters(TaskDraft.ruleNames,draft.repeat){update(draft.copy(repeat=it))}
                    TaskLabelField(owner,draft,enabled,::update)
                    OutlinedTextField(draft.person,{update(draft.copy(person=it.take(80)))},enabled=enabled,
                        colors=workspaceFieldColors(),shape=RoundedCornerShape(12.dp),
                        modifier=Modifier.fillMaxWidth(),singleLine=true,label={Text("关联人")})
                    draft.assets.forEach{a->key(a.id){TaskAttachment(owner,a){if(enabled)removing=a}}}
                }
                ErrorLine(failure)
                Row(Modifier.fillMaxWidth().padding(top=8.dp),verticalAlignment=Alignment.CenterVertically){
                    TextButton(enabled=enabled,onClick={startPicker(MoriEditor.PICK_FILES)}){Text("添加附件")}
                    TextButton(enabled=enabled,onClick={startPicker(MoriEditor.TAKE_PHOTO)}){Text("拍照")}
                    Spacer(Modifier.weight(1f))
                    Button(enabled=enabled&&(draft.text.isNotBlank()||draft.assets.isNotEmpty()),shape=RoundedCornerShape(10.dp),colors=ButtonDefaults.buttonColors(containerColor=MaterialTheme.colorScheme.primaryContainer,contentColor=MaterialTheme.colorScheme.onPrimaryContainer),onClick={commit(false)}){
                        Text(if(saving)"保存中"else"保存")
                    }
                }
            }
        }
    }
    pick()
    guard()
    if(confirm)AlertDialog(onDismissRequest={confirm=false},title={Text("删除待办？")},
        text={
            val target=memory.deletionTarget?:draft
            DeleteTaskSummary(target,owner.deletionNotice(if(target.assets.isNotEmpty())MoriEditor.REMOVE_WITH_FILES else MoriEditor.REMOVE_TASK))
        },
        confirmButton={TextButton(onClick={confirm=false;commit(true)}){Text("删除",color=MaterialTheme.colorScheme.error)}},
        dismissButton={TextButton(onClick={confirm=false}){Text("取消")}})
    removing?.let{asset->
        AlertDialog(onDismissRequest={removing=null},title={Text("移除附件？")},
            text={Text(if(asset.uri==null)"保存后，"+owner.deletionNotice(MoriEditor.REMOVE_ATTACHMENT)else"原文件会保留。")},
            confirmButton={TextButton(onClick={
                update(draft.copy(assets=draft.assets.filterNot{it.id==asset.id}))
                asset.camera?.delete()
                removing=null
            }){Text("移除")}},
            dismissButton={TextButton(onClick={removing=null}){Text("取消")}})
    }
}
