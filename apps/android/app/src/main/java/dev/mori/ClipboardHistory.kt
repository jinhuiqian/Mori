package dev.mori

import android.app.KeyguardManager
import android.content.Context
import org.json.JSONObject

internal class ClipboardHistoryStore(c:Context,peer:String){
 private val file=MoriReplicaFile(c.filesDir,peer,true)
 private var state=ClipboardHistoryState()
 @Volatile var revision=1L;private set
 internal val changes=kotlinx.coroutines.flow.MutableStateFlow(1L)
 var failed=false;private set
 init {
  try{file.read()?.let{state=ClipboardHistoryState.read(JSONObject(Bridge.unsealBytes(it)));state.validate();state.applyLocalConsent()}}
  catch(_:Exception){failed=true}
 }
 private var lastPrune=0L
 @Synchronized fun refreshRetention(){val now=System.currentTimeMillis();if(now-lastPrune<60000)return;update{it.prune(now)};lastPrune=now}
 @Synchronized fun snapshot():ClipboardHistoryState {check(!failed){"剪贴板历史暂时无法读取，原文件已保留。"};refreshRetention();return state.copy()}
 @Synchronized fun forSync():ClipboardHistoryState {check(!failed);refreshRetention();return state.forSync()}
 fun update(action:(ClipboardHistoryState)->Unit)=commit({true},action)
 @Synchronized fun commit(alive:()->Boolean,action:(ClipboardHistoryState)->Unit){
  check(!failed){"剪贴板历史暂时无法读取，原文件已保留。"}
  check(alive())
  val next=state.copy()
  action(next)
  if(next.sameContents(state))return
  val sealed=Bridge.sealBytes(next.json().toString())
  check(alive())
  file.write(sealed)
  state=next;revision++;changes.value=revision
 }
 @Synchronized fun find(id:String):ClipboardHistoryRow? {
  check(!failed){"剪贴板历史暂时无法读取，原文件已保留。"};refreshRetention()
  return state.rows.firstOrNull{it.id==id}?.copyRow()
 }
 @Synchronized fun formatsFor(item:ClipItem):Int{
  check(!failed&&!item.secret)
  refreshRetention()
  return checkNotNull(state.rows.firstOrNull(item::same)).formats()
 }
 @Synchronized fun mergeForCopy(ids:Any?,separator:Any?):String{
  check(!failed)
  refreshRetention()
  return mergedHistoryText(state.rows,ids,separator)
 }
 @Synchronized fun canRecord()=!failed&&state.recording
 @Synchronized fun capture(text:String,secret:Boolean){if(!state.recording||(secret&&!state.sensitive)||!ClipboardHistoryState.allowed(text))return;update{it.add(text,secret,0,System.currentTimeMillis())}}
 @Synchronized fun visiblePage(query:String,kind:Int,limit:Int):ClipPage{
  check(!failed)
  refreshRetention()
  val search=if(query.isEmpty())ClipSearch.empty else ClipSearch(query)
  val (matched,indices)=MoriLists.historyIndices(state.rows,search,kind,limit)
  return ClipPage(revision,matched,state.recording,state.sensitive,indices.map{ClipItem.from(state.rows[it],search)},file.bytes,state.rows.size)
 }
 @Synchronized fun query(query:String,type:String,offset:Int):Map<String,Any>{
  check(!failed)
  refreshRetention()
  val s=state
  val found=s.rows.filter{it.matches(query,type)}
  return mapOf("revision" to revision,"recording" to s.recording,"sensitive" to s.sensitive,
    "total" to s.rows.size,"bytes" to file.bytes,"matched" to found.size,
    "rows" to found.drop(offset.coerceIn(0,1000)).take(30).map{it.preview()})
 }
}
internal object ClipboardHistory {
 private val stores=PeerStores<ClipboardHistoryStore>()
 fun get(c:Context,peer:String=transferPeer(c))=stores.get(peer){ClipboardHistoryStore(c.applicationContext,peer)}
 fun release()=stores.release()
 fun canCapture(c:Context)=Bridge.paired(c)&&!c.getSystemService(KeyguardManager::class.java).isKeyguardLocked&&runCatching{get(c).canRecord()}.getOrDefault(false)
 fun capture(c:Context,text:String,secret:Boolean=false){if(canCapture(c))runCatching{get(c).capture(text,secret)}}
}
internal class ClipboardHistoryExchange(private val store:ClipboardHistoryStore,alive:()->Boolean={true}):
 SnapshotExchange<ClipboardHistoryState>(true,alive) {
 override val failed get()=store.failed
 override fun pending(since:Long)=synchronized(store){
  store.refreshRetention()
  if(since==store.revision)null else store.forSync() to store.revision
 }
 override fun count(state:ClipboardHistoryState)=state.rows.size
 override fun header(state:ClipboardHistoryState)=state.header()
 override fun open(header:JSONObject)=ClipboardHistoryState.readHeader(header).also{it.validate()}
 override fun row(state:ClipboardHistoryState,index:Int)=state.rows[index].also{check(!it.secret)}.json()
 override fun append(state:ClipboardHistoryState,item:JSONObject):Long{
  val row=ClipboardHistoryRow.read(item)
  require(!row.secret && ClipboardHistoryState.allowed(row.text))
  state.rows.add(row)
  return row.estimatedStorageBytes()
 }
 override fun commit(state:ClipboardHistoryState){
  store.commit(alive){it.merge(state,System.currentTimeMillis())}
 }
}
