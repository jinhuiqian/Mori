package dev.mori
import android.app.*
import android.content.*
import android.net.Uri
import android.os.*
import android.provider.MediaStore
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import org.json.*
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SSLSocket
data class ReceivedFile(val id:String,val name:String,val uri:String,val hash:String,val size:Long,val at:Long=0,val deleted:Boolean=false,val peer:String="",val confirmed:Boolean=true)
// A late confirmation can change while the user has the file menu open.
internal fun ReceivedFile.sameFile(other:ReceivedFile)=id==other.id&&peer==other.peer&&uri==other.uri&&
 name==other.name&&hash==other.hash&&size==other.size&&at==other.at&&!deleted&&!other.deleted
data class ReceivePresentation(val name:String="",val progress:Int=0,val phase:String="",val busy:Boolean=false,val eventId:Long=SystemClock.elapsedRealtimeNanos(),val id:String="",val peer:String="")
object FileReceiveManager {
 private var activeOfferId=""
 @Volatile private var activeOfferPeer=""
 @Synchronized fun cancelExpected(c:Context,id:String):Boolean {
  val view=presentation.value
  if(view.phase=="接收失败" && view.id==id && id.isNotBlank()){
   if(ReceiveFailures.get(c,id)!=null)return cancelFailure(c,id)
   return cancelCurrent(c)
  }
  val current=if(work?.isActive==true)activeOfferId else active?.id?:view.id
  if(id.isBlank() || current!=id || (active?.id!=id && view.id!=id) || (!view.busy && view.phase!="等待续传"))return false
  return cancelCurrent(c)
 }
 internal var availableSpaceForTest:Long?=null
 private data class WaitingOffer(val c:Context,val data:JSONObject,val pair:PairConfig,val generation:Long)
 private val wirePattern=Regex("[0-9a-f]{32}")
 private val digestPattern=Regex("[0-9A-F]{64}")
 private val cancellationReplies=CancellationReceipts()
 private val cancellationConnections=Semaphore(2)
 private var waitingOffer:WaitingOffer?=null;private val epoch=java.util.concurrent.atomic.AtomicLong()
 internal val failures get()=ReceiveFailures.visible
 val presentation=MutableStateFlow(ReceivePresentation())
 private data class Active(val pair:PairConfig,val id:String,val hash:String)
 @Volatile private var active:Active?=null
 private val cancelled=CancelledReceives()
 fun cancel(c: Context) { cancelCurrent(c) }

 // Run under the publication lock. Never turn an already saved file or a
 // pending publication into a cancellation tombstone.
 private fun resolveCancel(c:Context,id:String,peer:String,hash:String?):ReceiveCancel{
  val pending=IncomingJobs.get(c,id,peer)
  if(receiptSource==null||pending?.published==true)load(c)
  if(receiptSource==null)return ReceiveCancel.DEFER
  val current=active?.takeIf{it.id==id && transferPeer(it.pair)==peer}
  val failure=ReceiveFailures.get(c,id)?.takeIf{it.peer==peer}
  return receipts.resolveCancel(id,peer,hash,pending,current?.hash,failure?.hash)
 }
 private fun stopAttempt(id:String,peer:String){
  if(waitingOffer?.let{it.data.optString("id")==id&&transferPeer(it.pair)==peer}==true)
   waitingOffer=null
  // Keep the next offer, other pending acknowledgements and their backoff.
  if(activeOfferId!=id || activeOfferPeer!=peer)return
  work?.cancel()
  val socket=connection.getAndSet(null)?:return
  scope.launch{runCatching{socket.close()}}
 }
 @Synchronized private fun cancelCurrent(c: Context): Boolean {
  val item=active
  val id=item?.id?:presentation.value.id
  if(id.isBlank())return false
  // Capture the peer before dispatch. A later switch must not cancel a
  // different computer's staging file or send it a foreign receipt.
  val pair=runCatching{Bridge.config(c)}.getOrNull()?:return false
  val peer=transferPeer(pair)
  if(activeOfferPeer.isNotEmpty() && activeOfferPeer!=peer)return false
  if(item!=null && transferPeer(item.pair)!=peer)return false
  if(resolveCancel(c,id,peer,item?.hash)!=ReceiveCancel.CANCEL)return false
  rememberCancelled(c,id,peer)
  stopAttempt(id,peer)
  scope.launch {
   val stored=IncomingJobs.get(c,id,peer)
   if(stored!=null && !stored.published)IncomingJobs.discard(c,stored)
   runCatching{result(c,pair,id,item?.hash?:stored?.hash?:"",false,"file_cancelled")}
  }
  presentation.value=ReceivePresentation(phase="已取消")
  return true
 }

 private fun loadCancelled(prefs:SharedPreferences):Set<String>{
  val ids=prefs.getStringSet("cancelled",emptySet()).orEmpty()
  cancelled.load(ids){id->prefs.getStringSet("cancelledPeer-"+id,null)}
  return ids
 }

 @Synchronized private fun rememberCancelled(c:Context,id:String,peer:String){
  val prefs=c.getSharedPreferences("received_files",0)
  if(cancelled.contains(id,peer))return
  val ids=loadCancelled(prefs).toMutableSet()
  if(cancelled.contains(id,peer))return
  ids.add(id)
  val sources=cancelled.add(id,peer)
  val edit=prefs.edit().putStringSet("cancelled",ids)
  if(sources.isNotEmpty())edit.putStringSet("cancelledPeer-"+id,sources)
  edit.commit()
 }

 fun cancelOffers(c:Context,array:JSONArray?,from:PairConfig?=null){
  val pair=from?:runCatching{Bridge.config(c)}.getOrNull()?:return
  val peer=transferPeer(pair)
  if(array==null || runCatching{transferPeer(c)!=peer}.getOrDefault(true))return
  for(n in 0 until array.length()){
   val o=array.optJSONObject(n)?:continue
   val id=o.optString("id")
   val hash=o.optString("sha256").uppercase()
   if(!wirePattern.matches(id)||!digestPattern.matches(hash))continue
   if(!cancellationReplies.begin(peer,id,SystemClock.elapsedRealtime()))continue
   val previous=o.optString("retryOf").takeIf{it!=id && wirePattern.matches(it)}
   val fileName=o.optString("name")
   val size=o.optLong("size",-1)
   scope.launch{
    val sent=runCatching{
     val saved=synchronized(this@FileReceiveManager){
      // A cancellation can overtake a linked retry before an offer arrives.
      // Retire only the exact unpublished staging entry for this computer.
      if(transferPeer(c)!=peer)throw CancellationException("peer_changed")
      when(resolveCancel(c,id,peer,hash)){
       ReceiveCancel.SAVED->return@synchronized true
       ReceiveCancel.DEFER->throw CancellationException("receipt_unavailable")
       ReceiveCancel.CANCEL->Unit
      }
      rememberCancelled(c,id,peer)
      stopAttempt(id,peer)
      if(presentation.value.id==id && activeOfferPeer==peer)presentation.value=ReceivePresentation(phase="已取消")
      ReceiveFailures.remove(c,id,peer)
      if(previous!=null){
       val before=ReceiveFailures.get(c,previous)
       if(before!=null && before.belongsTo(peer,fileName,size,hash))ReceiveFailures.remove(c,previous,peer)
       if(presentation.value.id==previous&&activeOfferPeer==peer&&before?.hash==hash)
        presentation.value=ReceivePresentation(phase="已取消")
      }
      false
     }
     if(saved)return@runCatching cancellationConnections.withPermit{result(c,pair,id,hash,true)}
     IncomingJobs.get(c,id,peer)?.let{if(!it.published&&it.hash==hash)IncomingJobs.discard(c,it)}
     if(previous!=null)IncomingJobs.get(c,previous,peer)?.let{
      if(!it.published&&it.hash==hash&&it.name==fileName&&it.size==size)IncomingJobs.discard(c,it)
     }
     cancellationConnections.withPermit{result(c,pair,id,hash,false,"file_cancelled")}
    }.getOrDefault(false)
    cancellationReplies.finish(peer,id,SystemClock.elapsedRealtime(),sent)
   }
  }
 }
 fun resetPairView(){stop();ReceiveFailures.clearView();presentation.value=ReceivePresentation();status.value=""}
 fun retry(c:Context,id:String=presentation.value.id){
  if(id.isBlank())return
  val peer=runCatching{transferPeer(c)}.getOrNull()?:return
  val failure=ReceiveFailures.get(c,id)?:IncomingJobs.get(c,id,peer)?.takeUnless{it.published}?.let{
   ReceiveFailure(it.id,it.peer,it.name,it.hash,it.size,"file_io")
  }?:return
  if(failure.peer!=peer||cancelled.contains(id,peer)||!ReceiveFailures.beginRetry(c,failure))return
  val context=c.applicationContext
  scope.launch{
   try{
    val(pair,tls)=PeerConnector.open(context,5000)
    val reply=tls.use{
     if(transferPeer(pair)!=peer||cancelled.contains(id,peer))throw CancellationException("peer_changed")
     Transport.write(it,Transport.request(pair,"file_retry").put("transferId",id).put("sha256",failure.hash))
     Transport.read(it).also{answer->Transport.requireOk(answer)}
    }
    // A new attempt has its own identity. The download offer can win the
    // race with this acknowledgement, in which case no UI change is needed.
    val assigned=reply.optString("transferId").takeIf{wirePattern.matches(it)}
    val wire=assigned?:id
    if(runCatching{transferPeer(context)}.getOrNull()!=peer)return@launch
    synchronized(this@FileReceiveManager){
     if(wire!=id && !cancelled.contains(id,peer) && !cancelled.contains(wire,peer)
        && ReceiveFailures.get(context,id)==failure.copy(retrying=true)
        && receiptSource!=null && receipts.none{it.id==id||it.id==wire}){
      IncomingJobs.adoptRetry(context.filesDir,id,wire,peer,failure.name,failure.size,failure.hash)
     }
     if(ReceiveFailures.completeRetry(context,failure,wire)){
      if(presentation.value.id==id&&activeOfferPeer==peer)presentation.value=ReceivePresentation()
     }
    }
    if(assigned==null){
     // Legacy senders reuse the original id. A lost offer must not
     // leave the retry control permanently disabled.
     delay(30_000)
     if(runCatching{transferPeer(context)==peer}.getOrDefault(false))
      ReceiveFailures.completeRetry(context,failure,null)
    }
   }catch(_:Exception){
    if(runCatching{transferPeer(context)==peer}.getOrDefault(false))
     ReceiveFailures.completeRetry(context,failure,null)
   }
  }
 }
 @Synchronized fun cancelFailure(c:Context,id:String):Boolean{
  val pair=runCatching{Bridge.config(c)}.getOrNull()?:return false
  val peer=transferPeer(pair)
  if(active?.let{it.id==id && transferPeer(it.pair)==peer}==true)return cancelCurrent(c)
  val f=ReceiveFailures.get(c,id)?:return false
  if(peer!=f.peer||resolveCancel(c,id,peer,f.hash)!=ReceiveCancel.CANCEL)return false
  rememberCancelled(c,id,peer)
  stopAttempt(id,peer)
  ReceiveFailures.remove(c,id,peer)
  if(presentation.value.id==id && activeOfferPeer==peer)presentation.value=ReceivePresentation(phase="已取消")
  scope.launch{
   runCatching{
    IncomingJobs.get(c,id,peer)?.let{if(!it.published)IncomingJobs.discard(c,it)}
    result(c,pair,id,f.hash,false,"file_cancelled")
   }
  }
  return true
 }
 private val rotation=ReceiptRotation()
 private var receipts:List<ReceivedFile> = emptyList()
  set(value){field=value;rotation.replace(value)}
 private var receiptSource:String?=null
 private const val RECEIPTS_UNAVAILABLE=-10
 private const val RECEIPT_CONFLICT=-11
 private var folderMigration:Job?=null
 private fun scheduleFolderMigration(c:Context){
  if(folderMigration!=null)return
  val context=c.applicationContext
  folderMigration=scope.launch {
   synchronized(this@FileReceiveManager){
    try { val migrated=ReceiveFolderMigration.migrate(context,receipts.filterNot{it.deleted}.map{it.uri}+IncomingJobs.all(context).map{it.uri})
    persist(context,receipts.map{f->migrated.names[f.uri]?.let{f.copy(name=it)}?:f})
    if(migrated.failures>0)status.value="部分旧文件暂未迁移，将在下次启动时重试"
    } catch (_:Exception) { status.value="部分旧文件暂未迁移，将在下次启动时重试" }
   }
  }
 }
 val status=MutableStateFlow("");val recent=MutableStateFlow<List<ReceivedFile>>(emptyList())
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);private var receiptWork:Job?=null;private var work:Job?=null;private val connection=AtomicReference<SSLSocket?>(null)
 @Synchronized fun stop(){epoch.incrementAndGet();receiptWork?.cancel();receiptWork=null;rotation.reset();waitingOffer=null;work?.cancel();if(presentation.value.busy)presentation.value=presentation.value.copy(phase=if(cancelled.contains(presentation.value.id,activeOfferPeer))"已取消"else"等待续传",busy=false);try{connection.getAndSet(null)?.close()}catch(_:Exception){}}
 @Synchronized fun load(c:Context){
  val prefs=c.getSharedPreferences("received_files",0)
  loadCancelled(prefs)
  try{
   val raw=prefs.getString("items","[]")?:"[]"
   if(raw!=receiptSource){
    val saved=JSONArray(raw)
    receipts=(0 until saved.length()).map{
     val o=saved.getJSONObject(it)
     ReceivedFile(o.getString("id"),o.getString("name"),o.getString("uri"),o.getString("hash"),
      o.getLong("size"),o.optLong("at",0),o.optBoolean("deleted",false),o.optString("peer",""),o.optBoolean("confirmed",true))
    }
    receiptSource=raw
    recent.value=receipts.filterNot{it.deleted}
   }
  }catch(_:Exception){
   receiptSource=null;receipts=emptyList();recent.value=emptyList()
   return // Never replace an unreadable receipt store with an empty history.
  }
  scheduleFolderMigration(c)
  ReceiveFailures.removeCompleted(c,receipts)
  val jobs=IncomingJobs.all(c)
  for(j in jobs)if(j.published)runCatching{finishPublication(c,j)}
  if(active==null&&presentation.value.name.isBlank()){
   val peer=runCatching{transferPeer(c)}.getOrDefault("")
   jobs.lastOrNull{it.peer==peer&&!it.published&&!cancelled.contains(it.id,it.peer)&&!ReceiveFailures.has(c,it.id,it.peer)}?.let{j->
    activeOfferPeer=j.peer;presentation.value=ReceivePresentation(j.name,0,"等待续传",false,id=j.id,peer=j.peer)
   }
  }
 }
 @Synchronized private fun persist(c:Context,list:List<ReceivedFile>){
  check(receiptSource!=null)
  val array=JSONArray();list.forEach{array.put(JSONObject().put("id",it.id).put("name",it.name).put("uri",it.uri).put("hash",it.hash).put("size",it.size).put("at",it.at).put("deleted",it.deleted).put("peer",it.peer).put("confirmed",it.confirmed))}
  val json=array.toString()
  check(c.getSharedPreferences("received_files",0).edit().putString("items",json).commit())
  receiptSource=json;receipts=list;recent.value=list.filterNot{it.deleted}
 }
 // Called under the manager lock for both a newly verified download and crash recovery.
 private fun finishPublication(c:Context,j:IncomingJob):String{
  check(j.published && receiptSource!=null)
  if(receipts.any{it.id==j.id}){
   check(receipts.receiptStatus(j.id,j.hash,j.peer)==1)
  }else{
   check(IncomingJobs.length(c,j)==j.size)
   val values=ContentValues().apply{put(MediaStore.Downloads.IS_PENDING,0)}
   check(c.contentResolver.update(Uri.parse(j.uri),values,null,null)==1)
   val actual=IncomingJobs.publishedName(c,j)
   persist(c,listOf(ReceivedFile(j.id,actual,j.uri,j.hash,j.size,j.at,peer=j.peer,confirmed=false))+receipts)
  }
  IncomingJobs.remove(c,j)
  ReceiveFailures.remove(c,j.id,j.peer)
  return receipts.first{it.id==j.id}.name
 }
 @Synchronized internal fun wasReceived(c:Context,id:String,hash:String):Boolean{load(c);return receipts.any{it.id==id&&it.hash==hash}}
 @Synchronized private fun receiptStatus(c:Context,id:String,hash:String,peer:String):Int{
  load(c)
  if(receiptSource==null)return RECEIPTS_UNAVAILABLE
  if(receipts.any{it.id==id && it.hash!=hash})return RECEIPT_CONFLICT
  return receipts.receiptStatus(id,hash,peer)
 }
 @Synchronized fun deleteLocal(c:Context,id:String,expected:ReceivedFile?=null){
  load(c)
  val f=receipts.singleOrNull{it.id==id&&!it.deleted}
  if(expected!=null)check(f!=null&&f.sameFile(expected)){"Received file changed"}
  if(f==null)return
  val uri=Uri.parse(f.uri);require(uri.scheme=="content"&&uri.authority=="media")
  // If Android denies deletion, retain the tile and show the error. Never claim success.
  val count=c.contentResolver.delete(uri,null,null);if(count==0)c.contentResolver.query(uri,arrayOf("_id"),null,null,null)?.use{check(!it.moveToFirst()){ "File still exists" }}
  persist(c,receipts.map{if(it===f)it.copy(deleted=true)else it})
 }
 @Synchronized fun offer(context:Context,array:JSONArray?,from:PairConfig?=null){val offeredPair=from?:runCatching{Bridge.config(context)}.getOrNull()?:return;if(runCatching{transferPeer(context)!=transferPeer(offeredPair)}.getOrDefault(true))return;if(array==null||array.length()==0){waitingOffer=null;return};val o=array.optJSONObject(0)?:return;val id=o.optString("id");val name=o.optString("name");val hash=o.optString("sha256");val size=o.optLong("size",-1);val resumable=o.optInt("resume")==1
  val previous=o.optString("retryOf").takeIf{it!=id && wirePattern.matches(it)}
  if(!wirePattern.matches(id)||!digestPattern.matches(hash)||name.isBlank()||name.length>180||name.any{it=='/'||it=='\\'||it.code<32}||size<0||size>FileTransferService.MAX_SIZE)return
  if(work?.isCompleted==false){waitingOffer=WaitingOffer(context.applicationContext,JSONObject(o.toString()),offeredPair,epoch.get());return};waitingOffer=null;val generation=epoch.get();var mayRepeatCurrent=true
  val peer=transferPeer(offeredPair)
  val c=context.applicationContext;activeOfferId=id;activeOfferPeer=peer;work=scope.launch(start=CoroutineStart.LAZY){var stored:IncomingJob?=null;var pair:PairConfig?=null;var stage="storage";var tls:SSLSocket?=null;val lock=c.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"Mori:file-receive");val owner=currentCoroutineContext().job;val watchdog=launch{delay(600000);tls?.close();owner.cancel()}
   val workspace=Bridge.presentationGeneration.get()
   var savedName=name
   fun validate(){
    owner.ensureActive()
    if(generation!=epoch.get()||workspace!=Bridge.presentationGeneration.get())throw CancellationException("peer_changed")
   }
   fun presentable()=generation==epoch.get() && workspace==Bridge.presentationGeneration.get() && !cancelled.contains(id,peer)
   val feedback=object{var value:ReceivePresentation get()=presentation.value;set(value){
    synchronized(this@FileReceiveManager){if(presentable())presentation.value=value}
   }}
   val detail=object{var value:String get()=status.value;set(value){
    synchronized(this@FileReceiveManager){if(presentable())status.value=value}
   }}
   try{
    load(c)
    folderMigration?.join()
    pair=offeredPair
    ensureActive()
    check(transferPeer(c)==peer)
    synchronized(this@FileReceiveManager){
     validate()
     active=Active(pair,id,hash)
     if(previous!=null && cancelled.contains(previous,peer))rememberCancelled(c,id,peer)
     if(previous!=null && !cancelled.contains(id,peer)
        && receiptSource!=null && receipts.none{it.id==id||it.id==previous}){
      val failed=ReceiveFailures.get(c,previous)
      if(failed==null || failed.belongsTo(peer,name,size,hash)){
       IncomingJobs.adoptRetry(c.filesDir,previous,id,peer,name,size,hash)
       if(failed!=null)ReceiveFailures.remove(c,previous,peer)
      }
     }
     ReceiveFailures.remove(c,id,peer)
    }
    when(receiptStatus(c,id,hash,peer)){
     RECEIPTS_UNAVAILABLE->throw java.io.IOException("Receipt store unavailable")
     RECEIPT_CONFLICT,MoriTransfer.OTHER_COMPUTER->throw BridgeFailure("FILE_STATE","任务记录不匹配，请重新发送")
     1->{
      mayRepeatCurrent=false
      val confirmed=result(c,pair,id,hash,true)
      if(feedback.value.id==id)feedback.value=ReceivePresentation(name,100,if(confirmed)"已确认"else"等待电脑确认",false,id=id,peer=peer)
      return@launch
     }
    }
    if(cancelled.contains(id,peer)){mayRepeatCurrent=false;result(c,pair,id,hash,false,"file_cancelled");return@launch}
    feedback.value=ReceivePresentation(name,0,"准备接收",true,id=id,peer=peer)
    stored=IncomingJobs.get(c,id,peer)
    if(stored?.published==true)throw java.io.IOException("Pending publication")
    if(stored!=null&&(stored!!.hash!=hash||stored!!.size!=size||stored!!.name!=name))
     throw BridgeFailure("FILE_STATE","任务记录不匹配，请重新发送")
    val resumeLength=stored?.let{IncomingJobs.resumeLength(c,it)}
    if(resumeLength==null)stored=null
    validate()
    if(stored==null){val mime=android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.',"").lowercase())?:"application/octet-stream";val values=ContentValues().apply{put(MediaStore.Downloads.DISPLAY_NAME,name);put(MediaStore.Downloads.MIME_TYPE,mime);put(MediaStore.Downloads.RELATIVE_PATH,ReceiveFolderMigration.destination);put(MediaStore.Downloads.IS_PENDING,1)};val uri=c.contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI,values)?:throw java.io.IOException("Cannot prepare receive file");stored=IncomingJob(id,peer,name,size,hash,uri.toString());try{c.contentResolver.openFileDescriptor(uri,"rw")!!.use{};IncomingJobs.save(c,stored!!)}catch(e:Exception){c.contentResolver.delete(uri,null,null);throw e}}
    val j=stored!!
    val flow=TransferFlow(size)
    if(flow.fetch(resumable,resumeLength?:0L))IncomingJobs.truncate(c,j)
    val offset=flow.offset
    flow.checkSpace(availableSpaceForTest?:StatFs(Environment.getExternalStorageDirectory().path).availableBytes)
    lock.acquire(600000)
    feedback.value=ReceivePresentation(name,flow.initialProgress(),if(offset>0)"核对续传位置"else"正在接收",true,id=id,peer=peer)
    val prefix=c.contentResolver.openInputStream(Uri.parse(j.uri))!!.use{hashPrefix(it,offset,::validate)};stage="network";val(config,opened)=PeerConnector.open(c,30000);tls=opened;connection.set(opened);if(config.pin!=pair.pin||config.token!=pair.token)throw BridgeFailure("PAIR_CHANGED","配对已变化")
    opened.use{stream->
     validate()
     val request=Transport.request(config,"file_fetch").put("transferId",id);if(resumable)request.put("offset",offset).put("prefixSha256",prefix);Transport.write(stream,request);val ack=Transport.read(stream)
     if(!flow.download(ack,hash)){
      stage="storage"
      IncomingJobs.truncate(c,j)
      feedback.value=ReceivePresentation(name,0,"等待续传",false,id=id,peer=peer)
      return@launch
     }
     stage="storage"
     val descriptor=c.contentResolver.openFileDescriptor(Uri.parse(j.uri),"rw")!!
     ParcelFileDescriptor.AutoCloseOutputStream(descriptor).use { output ->
      android.system.Os.lseek(output.fd,offset,android.system.OsConstants.SEEK_SET)
      MoriStream.copy(stream.inputStream,output,flow.remaining,flow=flow,
       reading={stage="network"},writing={stage="storage"},guard=::validate,
       progress={progress->
        feedback.value=ReceivePresentation(name,progress,if(offset>0)"正在续传"else"正在接收",true,id=id,peer=peer)
       })
      validate()
      stage="storage"
      android.system.Os.fsync(output.fd)
     }
     flow.flushed()
     feedback.value=ReceivePresentation(name,100,"正在校验",true,id=id,peer=peer)
     val actual=c.contentResolver.openInputStream(Uri.parse(j.uri))!!.use{hashPrefix(it,size,::validate)}
     ensureActive()
     if(!flow.verified(actual==hash,actual==hash&&transferPeer(c)==peer)){
      IncomingJobs.truncate(c,j)
      throw BridgeFailure("file_hash","校验失败，请重试")
     }
     synchronized(this@FileReceiveManager){
      validate()
      check(transferPeer(c)==peer && receiptSource!=null)
      val committed=j.copy(published=true,at=System.currentTimeMillis())
      IncomingJobs.save(c,committed)
      stored=committed
      savedName=finishPublication(c,committed)
      feedback.value=ReceivePresentation(savedName,100,"已保存",false,id=id,peer=peer)
     }
    }
    mayRepeatCurrent=false
    detail.value="已保存 · $savedName"
    // Notification permission cannot decide whether a saved file is acknowledged.
    runCatching{ReceivedFileNotification.show(c,peer,id,stored?.at?:0L)}
    result(c,pair,id,hash,true)
   }catch(e:CancellationException){feedback.value=ReceivePresentation(name,feedback.value.progress,if(cancelled.contains(id,peer))"已取消"else"等待续传",false,id=id,peer=peer)}
   catch(e:Exception){
    if(receiptStatus(c,id,hash,peer)==1){
     mayRepeatCurrent=false
     feedback.value=ReceivePresentation(savedName,100,
      if(cancelled.contains(id,peer))"已保存"else"等待电脑确认",false,id=id,peer=peer)
    }else{
     val code=ReceiveErrors.code(e)
     val transient=ReceiveErrors.transient(e,stage)
     if(!transient)mayRepeatCurrent=false
     val report=synchronized(this@FileReceiveManager){
      if(transient||generation!=epoch.get()||cancelled.contains(id,peer)||
         !runCatching{transferPeer(c)==peer}.getOrDefault(false))false
      else{
       ReceiveFailures.put(c,ReceiveFailure(id,peer,name,hash,size,code))
       true
      }
     }
     feedback.value=ReceivePresentation(name,feedback.value.progress,if(transient)"等待续传"else"接收失败",false,id=id,peer=peer)
     detail.value=if(transient)"连接恢复后自动继续"else(e as? BridgeFailure)?.message?:"无法保存文件，请检查空间后重试"
     if(report&&pair!=null)runCatching{result(c,pair,id,hash,false,code)}
    }
   }
   finally{watchdog.cancel();if(active?.id==id)active=null;tls?.let{runCatching{it.close()};connection.compareAndSet(it,null)};if(cancelled.contains(id,peer))stored?.let{runCatching{if(!it.published)IncomingJobs.discard(c,it)}};if(lock.isHeld)lock.release()}
  }
  val launched=work!!
  launched.invokeOnCompletion{
   synchronized(this@FileReceiveManager){
    if(work!==launched)return@synchronized
    work=null
    val next=waitingOffer
    waitingOffer=null
    if(next!=null && acceptWaitingOffer(transferPeer(next.pair)==peer && next.data.optString("id")==id,
         mayRepeatCurrent,generation,next.generation,epoch.get()))offer(next.c,JSONArray().put(next.data),next.pair)
   }
  }
  launched.start()
 }
 @Synchronized private fun confirmed(c:Context,peer:String,proofs:Map<String,String>){
  if(receiptSource==null)load(c)
  val updated=receipts.acknowledge(peer,proofs)
  if(updated!==receipts)persist(c,updated)
  val view=presentation.value
  if(activeOfferPeer==peer&&view.phase=="等待电脑确认"&&view.id in proofs&&
      receipts.any{it.id==view.id&&it.hash==proofs[it.id]&&it.peer==peer&&it.confirmed}){
   presentation.value=view.copy(phase="已确认")
  }
 }
 @Synchronized fun confirmReceipts(c:Context,offered:String?=null){
  if(receiptWork?.isActive==true||!Bridge.paired(c))return
  val pair=runCatching{Bridge.config(c)}.getOrNull()?:return
  val peer=transferPeer(pair)
  val generation=epoch.get()
  val workspace=Bridge.presentationGeneration.get()
  fun current()=generation==epoch.get()&&workspace==Bridge.presentationGeneration.get()
  fun pending()=rotation.take(peer,SystemClock.elapsedRealtime(),offered,active?.takeIf{transferPeer(it.pair)==peer}?.id)
  val ready=if(receiptSource!=null)pending().ifEmpty{return} else null
  receiptWork=scope.launch{
   val items=ready?:synchronized(this@FileReceiveManager){
    if(!current())return@launch
    if(receiptSource==null)load(c)
    pending()
   }
   val proofs=mutableMapOf<String,String>()
   for(f in items){
    if(!isActive||!current())return@launch
    val accepted=runCatching{result(c,pair,f.id,f.hash,true,record=false)}.getOrDefault(false)
    if(accepted)proofs[f.id]=f.hash
    else synchronized(this@FileReceiveManager){
     if(current())rotation.failed(peer,f.id,SystemClock.elapsedRealtime())
    }
   }
   // Merge onto the latest list so a move or removal during network
   // I/O cannot be reversed by the response to an older snapshot.
   if(proofs.isNotEmpty())synchronized(this@FileReceiveManager){
    if(current())runCatching{confirmed(c,peer,proofs)}
   }
  }
 }
 private fun result(c:Context,pair:PairConfig,id:String,hash:String,success:Boolean,error:String="",record:Boolean=true):Boolean{
  if(Bridge.config(c).let{it.pin!=pair.pin||it.token!=pair.token})return false
  Transport.open(pair,{Bridge.networkSocket(c,pair.host)},10000).use{tls->
   Transport.write(tls,Transport.request(pair,"file_result").put("transferId",id)
    .put("sha256",hash).put("success",success).put("error",error))
   val answer=Transport.read(tls)
   if(answer.optString("reason")!="file_missing"||(!success&&error!="file_cancelled"))Transport.requireOk(answer)
   if(success&&record)confirmed(c,transferPeer(pair),mapOf(id to hash))
   return true
  }
 }
}
