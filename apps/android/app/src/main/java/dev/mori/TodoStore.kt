package dev.mori

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import org.json.JSONObject
import org.json.JSONArray
import java.io.File
import java.util.UUID

// Recurring attachments belong to the selected day, never the rule or its checks.
internal fun TodayTodo.Projection.attachmentOwners():Map<String,String> =
 entries.asSequence().filter{it.depth==0}.associate{
    val parent=if(it.kind=="routine")TodoRoutines.dayId(it.id,day)else it.id
    parent to it.id
 }

internal fun TodoRow.taskAsset(available:Boolean) =
 TaskAsset(id,text("name"),text("sha"),number("size"),available=available)

internal data class TaskExtras(val labels:List<String>,val person:String,val repeat:String,
                               val routine:String="",val minute:Int= -1)

internal class TodoStore(private val context:Context,val peer:String) {
 val directory=File(context.filesDir,"todo/$peer")
 private val file=MoriReplicaFile(context.filesDir,peer,false)
 private var state=TodoState()
 internal val blobGate=java.util.concurrent.locks.ReentrantLock()
 private val confirmed=java.util.concurrent.ConcurrentHashMap<String,String>()
 private val statuses=java.util.concurrent.ConcurrentHashMap<String,String>()
 fun confirm(id: String, sha: String) {
  val wasBusy = statuses.remove(id) != null
  if (confirmed.put(id, sha) != sha || wasBusy) touch()
 }
 fun forget(id:String){if(confirmed.remove(id)!=null)touch()}
 fun both(row:TodoRow)=has(row)&&confirmed[row.id]==row.text("sha")
 fun status(id:String,value:String){if(statuses.put(id,value)!=value)touch()}
 @Synchronized fun commitBlob(row:TodoRow,part:File,guard:()->Unit){guard();check(state.visible().any{it.id==row.id&&it.kind=="attachment"&&it.text("sha")==row.text("sha")&&it.number("size")==row.number("size")});check(part.renameTo(blob(row.id))){"todo_commit"};touch()}
 @Volatile var revision=1L;private set
 internal val changes=kotlinx.coroutines.flow.MutableStateFlow(1L)
 // Transfer progress changes the local view only. Do not send every to-do
 // (including deleted rows) again for each attachment status update.
 @Volatile internal var metadataRevision = 1L; private set
 @Synchronized fun changedMetadata(since: Long): Pair<TodoState, Long>? =
  if (metadataRevision == since) null else snapshot() to metadataRevision
 var failed=false;private set
 init{
  try{file.read()?.let{state=TodoState.read(JSONObject(Bridge.unsealBytes(it)));state.validate();TodoDetails.rememberUsedLabels(state)}}
  catch(_:Exception){failed=true}
 }
 @Synchronized fun attachment(id:String,sha:String):TodoRow? {check(!failed);return state.rows.firstOrNull{it.id==id&&it.kind=="attachment"&&it.text("sha")==sha&&state.live(it)}?.copyRow()}
 @Synchronized fun snapshot():TodoState {check(!failed){"待办资料暂时无法读取，原文件已保留。"};return state.copy()}
 // These projections escape with immutable scalar fields only. Keep the
 // original day/selection lock order and avoid copying the entire JSON store.
 @Synchronized fun todaySummary(day:String):MoriToday.Summary{
  check(!failed){"待办资料暂时无法读取，原文件已保留。"}
  return MoriToday.summary(state,day,revision)
 }
 @Synchronized fun todayRows(day:String):TodayTodo.Projection{
  check(!failed){"待办资料暂时无法读取，原文件已保留。"}
  return TodayTodo.project(state,day,revision)
 }
 @Synchronized fun todayEntry(day:String,key:String):TodayTodo.Entry?{
  check(!failed){"待办资料暂时无法读取，原文件已保留。"}
  return MoriToday.entry(state,day,key)
 }
 @Synchronized fun snapshotWithRevision()=snapshot() to revision
 fun update(change:(TodoState)->Unit)=commit({true},change)
 @Synchronized fun commit(alive:()->Boolean,change:(TodoState)->Unit){
  check(!failed){"待办资料暂时无法读取，原文件已保留。"}
  check(alive())
  val next=state.copy()
  change(next)
  TodoDetails.rememberUsedLabels(next)
  val value=next.checkedJson()
  if(value==state.json().toString())return
  val sealed=Bridge.sealBytes(value)
  check(alive())
  file.write(sealed)
  state=next;revision++;metadataRevision++;changes.value=revision;cleanupDeleted();TodoReminders.changed(context)
 }
 private fun cleanupDeleted(){val live=state.visible().filter{it.kind=="attachment"}.map{it.id}.toSet();File(directory,"files").listFiles()?.filter{it.extension=="blob"&&it.nameWithoutExtension !in live}?.forEach{it.delete()};state.rows.filter{it.kind=="attachment"&&it.id !in live}.forEach{File(blob(it.id).path+".part").delete();confirmed.remove(it.id);statuses.remove(it.id)}}
 fun blob(id:String):File {require(TodoState.identifier.matches(id));return File(directory,"files/$id.blob")}
 fun has(row:TodoRow)=blob(row.id).let{it.isFile&&it.length()==row.number("size")}
 @Synchronized fun touch(){revision++;changes.value=revision}
 fun bytes()=File(directory,"files").listFiles()?.sumOf{it.length()}?:0L
 fun import(parent:String,uri:Uri,valid:()->Boolean={true}):String {
  blobGate.lock();try{
  check(TodoChecklist.attachmentParent(snapshot(),parent)){"请先保存一条记录。"}
  require(uri.scheme=="content"){"请选择文件。"}
  var name="附件";var expected=-1L
  context.contentResolver.query(uri,arrayOf(OpenableColumns.DISPLAY_NAME,OpenableColumns.SIZE),null,null,null)?.use{cursor->if(cursor.moveToFirst()){name=cursor.getString(0)?.takeIf{it.isNotBlank()}?:name;if(!cursor.isNull(1))expected=cursor.getLong(1)}}
  name=name.replace('\u0000',' ').take(240)
  check(expected<=TodoState.FILE_LIMIT&&bytes()+maxOf(0,expected)<=STORAGE_LIMIT){"单个附件最多 1 GiB，此设备对的附件空间最多 5 GiB。"}
  val id=UUID.randomUUID().toString().replace("-","");val target=blob(id);target.parentFile!!.mkdirs();val temp=File(target.path+".part")
  try{
   fun guard(){check(valid()){ "设备已切换，附件未保存。" }}
   val free=minOf(STORAGE_LIMIT-bytes(),TodoState.FILE_LIMIT)
   check(free>=0){"附件空间不足或文件超过 1 GiB。"}
   val (size,hash)=try{
    context.contentResolver.openInputStream(uri)!!.use{input->
     temp.outputStream().use{output->
      MoriStream.prepare(input,output,free,::guard).also{output.fd.sync()}
     }
    }
   }catch(e:BridgeFailure){
    if(e.code=="FILE_LARGE")error("附件空间不足或文件超过 1 GiB。")
    throw e
   }
   synchronized(Bridge){
    guard()
    commit(valid){s->
     check(TodoChecklist.attachmentParent(s,parent)){"记录已删除。"}
     s.patch(id,"attachment",JSONObject().put("parent",parent).put("name",name)
      .put("size",size).put("sha",hash.lowercase()).put("created",System.currentTimeMillis()),0)
     check(temp.renameTo(target)){"附件保存失败。"}
    }
   }
   return id
  }catch(e:Exception){target.delete();throw e}finally{temp.delete()}
  }finally{blobGate.unlock()}
 }
 // Updates publish a separate copy after saving. These projections only read
 // that state and can run outside the store monitor.
 @Synchronized private fun readQueryState():Pair<TodoState,Long> {
  check(!failed){"待办资料暂时无法读取，原文件已保留。"}
  return state to revision
 }
 fun calendarMonth(month:java.time.YearMonth,checkActive:()->Unit):List<MoriToday.Summary>{
  val (snapshot,revision)=readQueryState()
  return MoriToday.month(snapshot,month,revision,checkActive=checkActive)
 }
 fun attachmentStatus(row:TodoRow):String = when{
  both(row)->"两端已保存"
  !statuses[row.id].isNullOrBlank()->statuses[row.id].orEmpty()
  has(row)->"本机已保存 · 等待另一端确认"
  else->"等待下载到本机"
 }
 fun labelChoices():List<String> = readQueryState().first.labelCatalog.sorted()

 fun reminderSchedule(now: Long): Pair<List<JSONObject>, Long?> {
  val snapshot = readQueryState().first
  return TodoActions.pending(snapshot, now) to TodoActions.nextAlarm(snapshot, now)
 }
 fun activeReminders(now:Long):List<org.json.JSONObject> = TodoActions.pending(readQueryState().first,now)

 fun nativeDay(iso:String):Triple<TodayTodo.Projection,Map<String,List<TaskAsset>>,Map<String,TaskExtras>> {
  val (snapshot,revision)=readQueryState()
  val current=TodayTodo.project(snapshot,iso,revision)
  val ids=current.entries.mapTo(hashSetOf()){it.id}
  val rows=snapshot.visible()
  val owners=current.attachmentOwners()
  val files=rows.asSequence().filter{it.kind=="attachment"&&it.text("parent") in owners}
      .sortedBy{it.number("created")}
      .groupBy({owners.getValue(it.text("parent"))},{it.taskAsset(has(it))})
  val rules=if(current.entries.any{it.kind=="routine"})TodoRoutines.rulesOn(rows,iso)else emptyMap()
  val labels=rows.filter{it.id in ids}.associate{r->
      val definition=rules[r.id]?.obj("definition")
      r.id to TaskExtras(TodoDetails.labels(r),r.details["relatedPerson"]?.value as? String?:"",
          r.obj("schedule")?.optString("repeat").orEmpty(),
          definition?.getJSONArray("days")?.let(::routinePeriod).orEmpty(),
          definition?.getInt("minute")?: -1)
  }
  return Triple(current,files,labels)
 }
 fun routineRows(day:java.time.LocalDate)=MoriRoutines.rows(readQueryState().first,day)
 fun nativePending(day:java.time.LocalDate,filter:String,offset:Int,pages:Int=1):Map<String,Any>{
  val (snapshot,revision)=readQueryState()
  return TodoPending.query(snapshot,day,filter,offset,revision,pages)
 }
 fun pendingPage(day:java.time.LocalDate,filter:String,offset:Int,pages:Int):TodoPending.Page{
  val (snapshot,revision)=readQueryState()
  return TodoPending.page(snapshot,day,filter,offset,revision,pages,::has)
 }
 fun pendingSchedule(entry:Map<String,Any>,expected:Long):TaskDraft{
  val (snapshot,version)=readQueryState()
  check(version==expected){"清单已变化，请重新选择。"}
  val id=entry.getValue("id") as String
  return if(entry["kind"]=="routine")TaskDraft.routine(snapshot,id,
      java.time.LocalDate.parse(entry["day"] as String),entry["ruleKey"] as String)
  else TaskDraft.load(snapshot,id)
 }
 fun query(query:String):Map<String,Any> {
  val (snapshot,version)=readQueryState()
  return queryData(snapshot,version,query,System.currentTimeMillis())
 }
 fun queryWithReminders(query:String):Pair<Map<String,Any>,List<Map<String,Any?>>> {
  val (snapshot,version)=readQueryState()
  val now=System.currentTimeMillis()
  return queryData(snapshot,version,query,now) to TodoActions.pending(snapshot,now).map{map(it)}
 }
 private fun queryData(snapshot:TodoState,version:Long,query:String,now:Long):Map<String,Any> {
  val visible=snapshot.visible()
  val items=visible.filter{it.kind=="item"||it.kind=="mark"}
  val attachments=visible.filter{it.kind=="attachment"}
  val term=query.trim()
  val fileMatches=if(term.isEmpty())null else attachments.asSequence()
   .filter{it.text("name").contains(term,true)}.map{it.text("parent")}.toSet()
  val found=items.filter{fileMatches==null||it.id in fileMatches||
   it.text("title").contains(term,true)||it.text("body").contains(term,true)}
  val parents=items.associateBy{it.id}
  return mapOf(
   "routines" to TodoRoutines.query(snapshot),"labels" to snapshot.labelCatalog.toList(),
   "revision" to version,"bytes" to bytes(),"limit" to STORAGE_LIMIT,"total" to items.size,
   "orders" to visible.filter{it.kind=="order"}.map{map(it.view())},
   "rows" to found.sortedByDescending{it.number("created")}.map{row->
    val view=row.view()
    if(row.kind=="item")view.put("actionDue",TodoActions.actionDue(row,now)?:JSONObject.NULL)
    map(view)
   },
   "attachments" to attachments.map{row->
    val available=has(row)
    map(row.view().put("available",available)
     .put("bothSaved",available&&confirmed[row.id]==row.text("sha")).put("status",statuses[row.id]?:""))
   },
   "occurrences" to visible.filter{it.kind=="occurrence"}.map{row->
    val view=row.view()
    val parent=parents[row.text("parent")]
    parent?.obj("schedule")?.let{schedule->
     val due=row.number("due")
     view.put("day",java.time.Instant.ofEpochMilli(due).atZone(java.time.ZoneId.of(schedule.getString("zone"))).toLocalDate().toString())
     view.put("scheduleKey",if(row.id==TodoState.occurrenceId(parent,due))parent.scheduleKey else "")
    }
    map(view)
   },
  )
 }
 companion object {
  const val STORAGE_LIMIT=5L*1024*1024*1024
  private fun value(v:Any?):Any?=when(v){JSONObject.NULL->null;is JSONObject->map(v);is JSONArray->(0 until v.length()).map{value(v.get(it))};else->v}
  fun map(o:JSONObject):Map<String,Any?> = o.keys().asSequence().associateWith{k->value(o.get(k))}
 }
}
internal object Todos {
 private val stores=PeerStores<TodoStore>()
 fun get(c:Context,peer:String=transferPeer(c))=stores.get(peer){TodoStore(c.applicationContext,peer)}
 fun release()=stores.release()
}

internal class TodoExchange(private val store:TodoStore,alive:()->Boolean={true}):
 SnapshotExchange<TodoState>(false,alive) {
 override val coordinated=true
 @Volatile private var acknowledged = emptyMap<String, String>()
 @Volatile private var received = emptyMap<String, String>()
 private fun attachments(snapshot: TodoState) = snapshot.visible()
  .filter { it.kind == "attachment" }.associate { it.id to it.text("sha") }

 // A separate file connection can outrun the metadata exchange. A peer knows
 // the attachment once it has sent that version or acknowledged our snapshot.
 fun knowsAttachment(row: TodoRow): Boolean {
  val sha = row.text("sha")
  return !blocked && sha.isNotEmpty() && (acknowledged[row.id] == sha || received[row.id] == sha)
 }

 override val failed get()=store.failed
 override fun pending(since:Long)=store.changedMetadata(since)
 override fun count(state:TodoState)=state.rows.size
 override fun header(state:TodoState):JSONObject {
  val schema=if(TodoChecklist.needsSchema3(state))3 else if(state.rows.any{it.kind.startsWith("routine")})2 else 1
  return JSONObject().put("version",schema).put("clock",state.clock)
   .put("base",state.desktopClock ?: -1L)
 }
 override fun open(header:JSONObject)=TodoState(header.getLong("clock")).also{it.validate()}
 override fun row(state:TodoState,index:Int)=state.rows[index].json()
 override fun append(state:TodoState,item:JSONObject):Long {
  val size=item.toString().toByteArray(Charsets.UTF_8).size
  state.rows.add(TodoRow.read(item))
  return size.toLong()
 }
 override fun commit(state:TodoState)=error("Unmatched desktop snapshot")
 override fun commitReply(state:TodoState,expected:Long):Long? = synchronized(store){
  if(store.metadataRevision!=expected)return@synchronized null
  store.commit(alive){it.acceptDesktop(state)}
  received=attachments(state)
  store.metadataRevision
 }
 override fun acknowledged(state:TodoState){acknowledged=attachments(state)}
}
