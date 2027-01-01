package dev.mori
import android.app.*
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.*
import android.provider.OpenableColumns
import androidx.core.content.IntentCompat
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import java.io.File
import java.io.IOException
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SSLSocket
import org.json.JSONObject

data class FileTransferState(val message:String="选择文件后自动发送。",val progress:Int=0,val busy:Boolean=false,val fileName:String="",val eventId:Long=SystemClock.elapsedRealtimeNanos(),val batchSummary:Boolean=false,val awaitingReceipt:Boolean=false,val transferId:String="",val step:SendingStep?=null) { internal fun progressFor(id:String)=if(busy&&transferId==id)progress else 0; internal fun waitingForReceipt(id:String)=busy&&transferId==id&&awaitingReceipt }
private fun SendingStep.status(task:OutgoingJob?)=FileTransferState(
    caption,busy=true,fileName=task?.name.orEmpty(),transferId=task?.id.orEmpty(),step=this
)
internal class RetainedOriginalFailure(cause:Throwable):IOException("Original retained for retry",cause)
// A network replacement can happen while PeerConnector.open is suspended.
// Only the connection made on the current path may start a file offer.
internal class OutgoingSocket<T : Any> {
 private var generation = 0L
 private var current: T? = null

 @Synchronized fun ticket() = generation
 @Synchronized fun attach(ticket: Long, socket: T): Boolean {
  if (ticket != generation || current != null) return false
  current = socket
  return true
 }
 @Synchronized fun release(socket: T) {
  if (current === socket) current = null
 }
 @Synchronized fun detach(): T? {
  generation++
  val old = current
  current = null
  return old
 }
}

class FileTransferService:Service(){
 companion object {
  val state=MutableStateFlow(FileTransferState());const val MAX_SIZE=1024L*1024*1024;@Volatile private var instance:FileTransferService?=null;private var lastRestore=0L
  private val remoteStarts=java.util.concurrent.ConcurrentHashMap<String,java.util.concurrent.CompletableFuture<Boolean>>()
  @Volatile internal var preparingBatch="";private set
  @Volatile internal var outgoingBatch=OutgoingBatch();private set
  internal val activeBatch get()=outgoingBatch.id
  internal val shares=ShareHandoff()
  internal fun reserveShare(target:ShareTarget,count:Int,busy:Boolean):ShareTicket? {
   val service=instance
   if(busy && (service?.job?.isActive!=true || service.cancelRequested))return null
   return shares.reserve(target,count,outgoingBatch,busy)
  }
  internal fun cancelBatch(c:Context,expected:String):Boolean {
   val selected=runCatching{transferPeer(c)}.getOrNull()?:return false
   val running=instance?:return false
   if(!outgoingBatch.canCancel(selected,expected,state.value.busy)||running.job?.isActive!=true)return false
   return running.cancelRunning()
  }
  internal fun progressFor(id:String)=state.value.progressFor(id)
  fun startRemote(c:Context,uris:ArrayList<Uri>,peer:String,batch:String=""):Boolean{
   if(state.value.busy||remoteStarts.isNotEmpty())return false
   val id=java.util.UUID.randomUUID().toString();val accepted=java.util.concurrent.CompletableFuture<Boolean>();remoteStarts[id]=accepted
   try{androidx.core.content.ContextCompat.startForegroundService(c,Intent(c,FileTransferService::class.java).putParcelableArrayListExtra("files",uris).putExtra("targetPeer",peer).putExtra("remoteStart",id).putExtra("libraryBatch",batch));return accepted.get(3,java.util.concurrent.TimeUnit.SECONDS)}catch(_:Exception){accepted.cancel(false);return false}finally{remoteStarts.remove(id)}
  }
  /** Camera output is already an app-owned JPEG. Move it into the same
   * durable queue without an extra URI copy or waiting for another batch. */
  internal fun queuePhoto(c: Context, file: File, peer: String, generation: Long): String {
   val size = file.length()
   require(size in 1..MAX_SIZE)
   val digest = hashFile(file)
   val name = "Mori_" + java.text.SimpleDateFormat("yyyyMMdd_HHmmss_SSS", java.util.Locale.ROOT)
    .format(java.util.Date()) + ".jpg"
   return synchronized(Bridge) {
    check(Bridge.presentationGeneration.get() == generation && transferPeer(c) == peer) { "computer changed" }
    val id = SentFiles.keepOriginal(c, name, size, file, "等待发送")
    try {
     OutgoingJobs.create(c, id, name, size, digest, peer, camera = true)
    } catch (e: Exception) {
     runCatching { SentFiles.mark(c, id, "照片已保留 · 可重试发送") }
     throw RetainedOriginalFailure(e)
    }
    id
   }
  }

  internal fun wakePhoto(c: Context, id: String): Boolean = runCatching {
    androidx.core.content.ContextCompat.startForegroundService(
        c, Intent(c, FileTransferService::class.java).putExtra("queuedPhoto", id)
    )
}.isSuccess

// Only wake the sender for an already queued JPEG. A failed upload first
// goes through the same source and commit checks as the transfer history.
internal suspend fun retryPhoto(c: Context, photo: CameraDelivery, expected: OutgoingJob): Boolean =
    withContext(Dispatchers.IO) {
        val caller = currentCoroutineContext()
        fun sameOwner() = Bridge.presentationGeneration.get() == photo.generation &&
            RememberedComputers.active.value == photo.peer &&
            !c.getSystemService(KeyguardManager::class.java).isDeviceLocked
        fun canRetry(): Boolean {
            caller.ensureActive()
            return sameOwner() && photo.canRetry(expected, OutgoingJobs.get(c, photo.id),
                transferPeer(c), Bridge.presentationGeneration.get())
        }
        if (expected.phase == "failed") {
            OutgoingJobs.retry(c, photo.id, guard = { caller.ensureActive() }) { canRetry() }
        } else {
            synchronized(Bridge) { check(canRetry()) }
        }
        caller.ensureActive()
        check(sameOwner())
        instance?.schedule?.retryNow(photo.id)
        wakePhoto(c, photo.id)
    }

fun resumePending(c:Context){if(instance?.job?.isActive==true||state.value.busy||!Bridge.paired(c)||SystemClock.elapsedRealtime()-lastRestore<3000)return;lastRestore=SystemClock.elapsedRealtime();if(runCatching{OutgoingJobs.pending(c).isNotEmpty()}.getOrDefault(false))try{androidx.core.content.ContextCompat.startForegroundService(c,Intent(c,FileTransferService::class.java))}catch(_:Exception){state.value=FileTransferState("已暂停 · 打开 Mori 后继续发送")}}
  suspend fun retry(c:Context,id:String,allowed:()->Boolean={true}){
   withContext(Dispatchers.IO){
    val caller=currentCoroutineContext()
    OutgoingJobs.retry(c,id,guard={caller.ensureActive()},allowed=allowed)
   }
   instance?.schedule?.retryNow(id)
   instance?.retryWake?.trySend(Unit)
   lastRestore=0
   resumePending(c)
  }
  internal fun peerReady(peer:String,generation:Long){
   if(generation!=Bridge.presentationGeneration.get() || peer.isBlank() || outgoingBatch.peer!=peer)return
   val running=instance?:return
   if(!running.cancelRequested && running.schedule.peerReady())running.retryWake.trySend(Unit)
  }
  fun networkChanged(available:Boolean,closeOld:Boolean){
   instance?.let{running->
    if(closeOld)running.disconnectTransfer()
    running.schedule.networkChanged(available,SystemClock.elapsedRealtime())
    running.retryWake.trySend(Unit)
   }
  }
  fun cancel(c:Context){cancelBatch(c,activeBatch)}
 }
 private val schedule=BatchSendSchedule();private val feedbackGate=Any();private var preparationFeedback:FileTransferState?=null;private val preparationInput=AtomicReference<java.io.InputStream?>(null);private val preparationSignal=AtomicReference<CancellationSignal?>(null)
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
 private val socket=OutgoingSocket<SSLSocket>()
 private var job:Job?=null;@Volatile private var cancelRequested=false;@Volatile private var current:OutgoingJob?=null;private var cancelTarget:OutgoingJob?=null;private val retryWake=kotlinx.coroutines.channels.Channel<Unit>(kotlinx.coroutines.channels.Channel.CONFLATED)

 @OptIn(ExperimentalCoroutinesApi::class)
 private fun disconnectTransfer() {
  val old = socket.detach() ?: return
  // Only close the detached socket. A new transfer can already be running
  // when the IO worker starts, or the service scope can be shutting down.
  scope.launch(start=CoroutineStart.ATOMIC) { runCatching { old.close() } }
 }
 // The UI reserves one local dispatch before starting this service. A
 // recovery wakeup can already be in the main looper in that small interval.
 private val notice by lazy { SendingFileNotification(this) }
 private var pendingShare: Intent? = null
 private var pendingPhoto: String? = null
 private var newestStart = 0
 private fun announce(value:FileTransferState){
  synchronized(feedbackGate){ if(!cancelRequested&&instance===this)state.value=value }
 }
 @OptIn(ExperimentalCoroutinesApi::class)
 private fun cancelRunning():Boolean{
  synchronized(feedbackGate){
   if(cancelRequested||job?.isActive!=true||instance!==this)return false
   cancelTarget=current
   cancelRequested=true
   shares.cancelAfter(outgoingBatch.id)
   state.value=SendingStep.Cancelling.status(current)
  }
  job?.cancel()
  // Never wait for a remote content provider or TLS close on the UI
  // thread. Detach these handles now, before a later batch can start.
  val signal=preparationSignal.getAndSet(null)
  val input=preparationInput.getAndSet(null)
  val remote=socket.detach()
  scope.launch(start=CoroutineStart.ATOMIC){
   runCatching{remote?.close()}
   runCatching{signal?.cancel()}
   runCatching{input?.close()}
  }
  return true
 }
 override fun onCreate(){super.onCreate();instance=this;File(cacheDir,"file-transfer").listFiles()?.filter{it.name.startsWith("send-")&&it.name.endsWith(".part")}?.forEach{it.delete()}}
 override fun onBind(i:Intent?)=null
 @OptIn(ExperimentalCoroutinesApi::class)
 override fun onStartCommand(i:Intent?,flags:Int,startId:Int):Int{
  newestStart = startId
  val remoteId=i?.getStringExtra("remoteStart")
  val remote=remoteId?.let{remoteStarts[it]}
  if(remoteId!=null && (remote==null || remote.isCancelled || job!=null)){
   remote?.complete(false)
   if(job==null)stopSelf(startId)
   return START_NOT_STICKY
  }
  val share=i?.takeIf{it.hasExtra("shareGeneration")}
  val bound=share?.let{ShareTarget(it.getStringExtra("targetPeer").orEmpty(),it.getLongExtra("shareGeneration",0))}
  val ticket=share?.getStringExtra("shareTicket")
  if(bound!=null && !shares.current(ticket,bound)){
   // The preceding batch may have been cancelled while Android delivered
   // the service intent. Never let it claim a later reservation.
   if(job==null)stopSelf(startId)
   return START_NOT_STICKY
  }
  if(bound!=null && !bound.current(runCatching{transferPeer(this)}.getOrDefault(""),Bridge.presentationGeneration.get())){
   shares.release(ticket)
   if(job==null){
    state.value=FileTransferState(SHARE_CHANGED)
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf(startId)
   }else android.widget.Toast.makeText(this,SHARE_CHANGED,android.widget.Toast.LENGTH_SHORT).show()
   return START_NOT_STICKY
  }
  val selectedPeer=if(job!=null)outgoingBatch.peer else i?.getStringExtra("targetPeer")?:runCatching{transferPeer(this)}.getOrDefault("")
  if(job==null)notice.start(selectedPeer)
  if(job != null) {
   if(share!=null){
    // Keep the URI grants owned by this foreground service until the
    // current send finishes. Never merge into another batch or peer.
    if(cancelRequested || outgoingBatch.peer!=bound?.peer) {
     shares.release(ticket)
     android.widget.Toast.makeText(this,if(cancelRequested)"发送已取消" else SHARE_CHANGED,android.widget.Toast.LENGTH_SHORT).show()
    }else pendingShare=share
   }
   // A shot may land between the sender's last empty-queue check and teardown.
   i?.getStringExtra("queuedPhoto")?.let { pendingPhoto = it; retryWake.trySend(Unit) }
   return START_STICKY
  }
  if(share!=null && !shares.release(ticket)){
   stopForeground(STOP_FOREGROUND_REMOVE)
   stopSelf(startId)
   return START_NOT_STICKY
  }
  val selected=i?.let{IntentCompat.getParcelableArrayListExtra(it,"files",Uri::class.java)}?:arrayListOf();val batch=i?.getStringExtra("libraryBatch").orEmpty();if(batch.isNotEmpty())LibraryBatches.create(this,batch,selectedPeer,selected.size);preparingBatch=batch;cancelRequested=false
  schedule.begin()
  cancelTarget=null
  val members=SendMembers(selectedPeer)
  outgoingBatch=OutgoingBatch(selectedPeer,java.util.UUID.randomUUID().toString())
  state.value=FileTransferState(if(selected.isEmpty())"正在恢复传输…" else "正在准备文件…",0,true)
  notice.watch(scope,state)
  remote?.complete(true)
  val owner=outgoingBatch.id
  // Cancellation can arrive immediately after the service starts. The
  // coroutine must enter its cleanup block even before the first file.
  job=scope.launch(start=CoroutineStart.ATOMIC){
   var completed=0;var preparationFailures=0;var retainedFailures=0;var transferFailures=0
   var outcome:FileTransferState?=null
   fun checkSelection(){
    if(bound!=null && !bound.current(transferPeer(this@FileTransferService),Bridge.presentationGeneration.get()))
      throw CancellationException("peer_changed")
   }
   try{
    currentCoroutineContext().ensureActive()
    checkSelection()
   require(selected.size<=SHARE_LIMIT&&selected.all{it.scheme=="content"});require(selectedPeer.matches(Regex("[0-9A-F]{64}")))
   coroutineScope {
    val preparing=java.util.concurrent.atomic.AtomicBoolean(true)
    val producer=launch {
     try{val sources=selected.mapIndexedNotNull{index,uri->try{checkSelection();describe(uri,index)}catch(e:CancellationException){throw e}catch(e:Exception){currentCoroutineContext().ensureActive();preparationFailures++;recordPreparationFailure("文件 ${index+1}",0)}}.sortedWith(compareBy<SendSource>{if(it.size<0)Long.MAX_VALUE else it.size}.thenBy{it.index})
      for((index,source) in sources.withIndex()){currentCoroutineContext().ensureActive();if(transferPeer(this@FileTransferService)!=selectedPeer)throw CancellationException("peer_changed");try{checkSelection();prepare(source,index+1,sources.size,selectedPeer,members,batch,bound?.generation)}catch(e:CancellationException){throw e}catch(e:Exception){currentCoroutineContext().ensureActive();if(e is RetainedOriginalFailure)retainedFailures++ else{preparationFailures++;recordPreparationFailure(source.name,source.size)}};retryWake.trySend(Unit)}
     }finally{
      preparing.set(false)
      synchronized(feedbackGate){preparationFeedback=null}
      LibraryBatches.finishPreparation(this@FileTransferService,batch,cancelRequested)
      if(instance===this@FileTransferService && outgoingBatch.id==owner)preparingBatch=""
      retryWake.trySend(Unit)
     }
    }
    try{while(isActive){
      if(transferPeer(this@FileTransferService)!=selectedPeer)throw CancellationException("peer_changed")
      val pending=OutgoingJobs.pending(this@FileTransferService)
      currentCoroutineContext().ensureActive()
      if(!cancelRequested)pending.forEach(members::include)
      val now=SystemClock.elapsedRealtime()
      val task=schedule.next(pending,now)
      if(task==null){
       if(!preparing.get()&&pending.isEmpty())break
       if(!preparing.get()&&pending.isNotEmpty()){
        announce(schedule.waitingStep(pending,now).status(pending.singleOrNull()))
       }
       withTimeoutOrNull(schedule.waitMillis(pending,now)){retryWake.receive()}
       continue
      }
      val started=schedule.ticket()
      synchronized(feedbackGate){
       if(cancelRequested)throw CancellationException("cancelled")
       current=task
       state.value=SendingStep.Checking.status(task)
      }
      SentFiles.inUse.add(task.id)
      try {
       if(sendWithResume(task)) completed++
       members.finished(task)
       schedule.done(task.id)
      } catch (e: CancellationException) {
       withContext(NonCancellable) { OutgoingJobs.mark(this@FileTransferService, task, "paused") }
       throw e
      } catch (e: Exception) {
       currentCoroutineContext().ensureActive()
       when(val decision=MoriTransfer.failure(e)) {
        MoriTransfer.RETRY_JOB, MoriTransfer.RETRY_LINK -> {
         OutgoingJobs.mark(this@FileTransferService, task, "paused")
         schedule.failed(task.id,SystemClock.elapsedRealtime(),decision==MoriTransfer.RETRY_LINK,started,(e as? BridgeFailure)?.code)
        }
        else -> {
         val phase=if(decision==MoriTransfer.CANCELLED) "cancelled" else "failed"
         OutgoingJobs.mark(this@FileTransferService, task, phase, (e as? BridgeFailure)?.message?:"发送失败 · 可重试")
         transferFailures++
         members.finished(task)
         schedule.done(task.id)
        }
       }
      }
      finally{SentFiles.inUse.remove(task.id);synchronized(feedbackGate){current=null;if(!cancelRequested)preparationFeedback?.let{state.value=it}}}
     }
    }finally{producer.cancel();stopPreparation()}
   }
   val suffix=buildList{if(preparationFailures>0)add("$preparationFailures 项准备失败，请重新选择");if(retainedFailures>0)add("$retainedFailures 项副本已保留，请查看发送记录");if(transferFailures>0)add("$transferFailures 项未发送，可在记录中处理")}.joinToString(" · ")
   val summary=when{
    completed>0->"电脑已保存 $completed 个文件"
    suffix.isNotEmpty()->"本批未发送成功"
    else->"本批处理完成"
   }
   outcome=FileTransferState(summary+
        (if(suffix.isNotEmpty())" · $suffix"else""),100,false,batchSummary=true)
  } catch(e:CancellationException){
   withContext(NonCancellable){
    if(cancelRequested){
     val target=cancelTarget
     val stopped=OutgoingJobs.cancelMembers(this@FileTransferService,members,target)
     val saved=stopped&&target!=null&&runCatching{cancelRemote(target)}.getOrDefault(false)
     if(saved&&target!=null){
      val receipt=OutgoingJobs.mark(this@FileTransferService,target,"sent")
      if(receipt.wire==target.wire&&receipt.phase=="sent")completed++
     }
     val message=if(completed>0)"电脑已保存 $completed 个文件，已停止后续发送" else "已取消发送，本机原件已保留。"
     outcome=FileTransferState(message,batchSummary=true)
    }else{
     outcome=FileTransferState(if(bound!=null&&e.message=="peer_changed")SHARE_CHANGED else "已暂停 · 连接恢复后自动续传")
    }
   }
  } catch(e:Exception){
   outcome=FileTransferState((e as? BridgeFailure)?.message?:"准备失败，已完成准备的原件会保留。")
  } finally{
   runCatching{LibraryBatches.finishPreparation(this@FileTransferService,batch,cancelRequested)}
   stopPreparation()
   runCatching{socket.detach()?.close()}
   current?.let{SentFiles.inUse.remove(it.id)}
   current=null
   withContext(NonCancellable+Dispatchers.Main){
    if(instance!==this@FileTransferService || outgoingBatch.id!=owner)return@withContext
    // Only this main-thread handoff may announce idle. Until now a waiting
    // picker must not try to submit to a worker which is still cleaning up.
    job=null
    preparingBatch=""
    outgoingBatch=outgoingBatch.copy(id="")
    notice.clear()
    val queued=pendingShare
    pendingShare=null
    val next=queued?.takeIf{!cancelRequested && shares.waiting.value?.id==it.getStringExtra("shareTicket")}
    if(queued!=null && next==null)shares.release(queued.getStringExtra("shareTicket"))
    val photo=pendingPhoto
    pendingPhoto=null
    if(next!=null && scope.isActive){
     onStartCommand(next,0,newestStart)
    }else if(photo!=null && scope.isActive &&
       runCatching{OutgoingJobs.get(this@FileTransferService,photo)?.let{it.phase=="queued" && it.peer==transferPeer(this@FileTransferService)}==true}.getOrDefault(false)){
     onStartCommand(null,0,newestStart)
    }else{
     state.value=outcome?:FileTransferState("发送未完成，请检查发送记录")
     stopForeground(STOP_FOREGROUND_REMOVE)
     stopSelf(newestStart)
    }
   }
  }
  };return START_STICKY
 }
 private data class SendSource(val uri:Uri,val index:Int,val name:String,val size:Long)
 private fun stopPreparation(){runCatching{preparationSignal.getAndSet(null)?.cancel()};runCatching{preparationInput.getAndSet(null)?.close()}}
 private suspend fun describe(uri:Uri,index:Int):SendSource{val signal=CancellationSignal();preparationSignal.set(signal);try{currentCoroutineContext().ensureActive();var name="附件.bin";var size=-1L;contentResolver.query(uri,arrayOf(OpenableColumns.DISPLAY_NAME,OpenableColumns.SIZE),null,null,null,signal)?.use{cursor->if(cursor.moveToFirst()){val n=cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME);if(n>=0)name=cursor.getString(n)?:name;val s=cursor.getColumnIndex(OpenableColumns.SIZE);if(s>=0&&!cursor.isNull(s))size=cursor.getLong(s)}};return SendSource(uri,index,transferCopyName(name),size)}finally{preparationSignal.compareAndSet(signal,null)}}
 private fun recordPreparationFailure(name:String,size:Long):SendSource?{runCatching{SentFiles.preparationFailed(this,name,size.coerceAtLeast(0))};return null}
 private suspend fun prepare(source:SendSource,index:Int,total:Int,peer:String,members:SendMembers,batch:String="",expectedGeneration:Long?=null){
  val name=source.name;if(source.size>MAX_SIZE)throw BridgeFailure("FILE_LARGE","单个文件最大 1 GB。")
  val temp=File.createTempFile("send-",".part",File(cacheDir,"file-transfer").apply{mkdirs()});val lock=newLock("prepare");val signal=CancellationSignal();preparationSignal.set(signal)
  try{
   val task=currentCoroutineContext()
   val generation=expectedGeneration?:Bridge.presentationGeneration.get()
   fun validate(){
    task.ensureActive()
    if(generation!=Bridge.presentationGeneration.get()||signal.isCanceled)throw CancellationException("peer_changed")
   }
   validate()
   if(transferPeer(this)!=peer)throw CancellationException("peer_changed")
   lock.acquire(600000)
   synchronized(feedbackGate){
    val feedback=FileTransferState("正在准备 $index/$total · $name",0,true,name)
    preparationFeedback=feedback
    if(current==null&&!cancelRequested)state.value=feedback
   }
   val (size,sha)=(contentResolver.openAssetFileDescriptor(source.uri,"r",signal)
      ?:throw IOException("source unavailable")).use{asset->
    asset.createInputStream().use{input->
     preparationInput.set(input)
     try{temp.outputStream().use{output->
      MoriStream.prepare(input,output,MAX_SIZE,::validate).also{output.fd.sync()}
     }}finally{preparationInput.compareAndSet(input,null)}
    }
   }
   validate()
   withContext(NonCancellable){
    synchronized(Bridge){
     validate()
     if(transferPeer(this@FileTransferService)!=peer)throw CancellationException("peer_changed")
     val id=SentFiles.keepOriginal(this@FileTransferService,name,size,temp,"等待发送")
     try{
      members.include(OutgoingJobs.create(this@FileTransferService,id,name,size,sha,peer))
      LibraryBatches.prepared(this@FileTransferService,batch,id)
     }catch(e:Exception){
      runCatching{SentFiles.mark(this@FileTransferService,id,"准备完成 · 可重试发送")}
      throw RetainedOriginalFailure(e)
     }
    }
   }
  }finally{preparationSignal.compareAndSet(signal,null);temp.delete();if(lock.isHeld)lock.release()}
 }

 private fun newLock(label:String)=getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"Mori:$label")
 private suspend fun sendWithResume(task:OutgoingJob):Boolean {
  if(task.peer!=transferPeer(this))throw CancellationException("peer_changed")
  if(!OutgoingJobs.beginSending(this,task))return false
  sendAttempt(task)
  val saved=OutgoingJobs.mark(this,task,"sent")
  return saved.wire==task.wire&&saved.phase=="sent"
 }
 private suspend fun sendAttempt(task: OutgoingJob) {
  SentFiles.load(this)
  val row = SentFiles.files.value.firstOrNull { it.id==task.id }
    ?: throw BridgeFailure("FILE_MISSING","本机原件不存在，请重新选择文件。")
  val owned = SentFiles.originalFile(this,row)
    ?: throw BridgeFailure("FILE_MISSING","本机原件不存在，请重新选择文件。")
  val lock = newLock("file-transfer")
  var opened: SSLSocket?=null
  var watchdog: Job?=null
  val flow = TransferFlow(task.size)
  val context=currentCoroutineContext()
  val generation=Bridge.presentationGeneration.get()
  fun validate(){
   context.ensureActive()
   if(generation!=Bridge.presentationGeneration.get())throw CancellationException("peer_changed")
  }
  try {
   // Windows expects the first command within seven seconds of opening
   // the socket. Keep slow local reads outside that handshake deadline.
   validate()
   if(!PeerNetworkMonitor.available(this))throw BridgeFailure("WIFI_REQUIRED","局域网已断开")
   lock.acquire(600000)
   val original=VerifiedSend.check(owned,task,::validate)
   validate()
   // The native flow permits one reconnect with restart=true after a bad prefix.
   for (round in 0..1) {
    validate()
    if(task.peer!=transferPeer(this))throw CancellationException("peer_changed")
    announce(SendingStep.Connecting.status(task))
    val path = socket.ticket()
    val (config,tls) = PeerConnector.open(this,30000)
    opened=tls
    validate()
    if(!socket.attach(path,tls))throw BridgeFailure("FILE_NETWORK","网络已切换，正在重新连接")
    if(task.peer!=transferPeer(config) || task.peer!=transferPeer(this)) {
     tls.close()
     throw BridgeFailure("PAIR_CHANGED","连接电脑已变化，任务未发送。")
    }
    watchdog?.cancel()
    watchdog=scope.launch { delay(600000);runCatching { tls.close() } }
    validate()
    original.requireUnchanged()
    tls.use {
     Transport.write(tls,Transport.request(config,"file_send").put("file",task.fileOffer(flow.restart)))
     val ready = Transport.read(tls)
     if(ready.optBoolean("ok") && ready.optString("reason")=="file_saved") {
      flow.receipt(ready,task.hash)
      return
     }
     requireReply(ready,"file_ready")
     if(!flow.ready(ready) { offset ->
         announce(SendingStep.Resuming.status(task))
         original.prefix(offset,::validate)
     })return@use
     original.requireUnchanged()
     currentCoroutineContext().ensureActive()
     if(task.peer!=transferPeer(this))throw CancellationException("peer_changed")
     announce(FileTransferState(if(flow.offset>0)"正在续传" else "正在发送",busy=true,fileName=task.name,transferId=task.id))
     owned.inputStream().use { input ->
      input.channel.position(flow.offset)
      try {
       MoriStream.copy(input,tls.outputStream,flow.remaining,flow=flow,guard=::validate,progress={progress->
        announce(FileTransferState(if(flow.offset>0)"正在续传" else "正在发送",
            progress,true,task.name,transferId=task.id))
       })
      }catch(_:java.io.EOFException){
       throw BridgeFailure("FILE_CHANGED","本机副本已变化，请重新选择文件。")
      }
     }
     validate()
     flow.flushed()
     announce(FileTransferState("电脑正在校验并保存",100,true,task.name,awaitingReceipt=true,transferId=task.id))
     val ack=Transport.read(tls)
     requireReply(ack,"file_saved")
     flow.receipt(ack,task.hash)
     return
    }
    socket.release(tls)
   }
   throw BridgeFailure("FILE_HASH","续传数据校验失败，请重试。")
  } catch(e: Exception) {
   if(flow.ambiguousLegacyFailure(e))
    throw BridgeFailure("FILE_LEGACY","电脑版本不支持续传，请先检查是否已收到，再更新电脑重试。")
   throw e
  } finally {
   watchdog?.cancel()
   opened?.let { socket.release(it);runCatching { it.close() } }
   if(lock.isHeld)lock.release()
  }
 }
 private fun requireReply(reply:JSONObject,expected:String){if(reply.optBoolean("ok")&&reply.optString("reason")==expected)return;val reason=reply.optString("reason");throw BridgeFailure(when(reason){"device_inactive"->"DEVICE_INACTIVE";"file_busy"->"FILE_BUSY";"file_cancelled"->"FILE_CANCELLED";"file_network"->"FILE_NETWORK";else->"FILE_FAILED"},when(reason){"device_inactive"->"请在电脑的设备菜单选中这台手机";"file_busy"->"电脑正在接收其他文件";"file_invalid"->"文件名或大小不受支持，请更名后重新选择";"file_cancelled"->"电脑取消了接收";"file_space"->"电脑空间不足，清理后可重试";"file_hash","file_prefix"->"文件校验失败，可重试";"file_conflict","file_state"->"任务记录不匹配，请重新发送";"unauthorized"->"配对已失效，请重新连接";"file_network"->"连接已中断";else->"电脑无法保存，可检查接收位置后重试"})}
 private fun cancelRemote(task:OutgoingJob):Boolean{
  val epoch=Bridge.presentationGeneration.get()
  if(task.peer!=transferPeer(this))return false
  val (config,tls)=PeerConnector.open(this,3000)
  return tls.use{
   if(task.peer!=transferPeer(config)||epoch!=Bridge.presentationGeneration.get())return false
   Transport.write(tls,Transport.request(config,"file_cancel").put("transferId",task.wire).put("sha256",task.hash))
   val reply=Transport.read(tls)
   epoch==Bridge.presentationGeneration.get()&&task.peer==transferPeer(this)&&task.savedBeforeCancellation(reply)
  }
 }
 override fun onDestroy(){
  if(instance===this){
   instance=null
   if(outgoingBatch.id.isNotEmpty()){
    preparingBatch=""
    outgoingBatch=outgoingBatch.copy(id="")
    state.value=FileTransferState("已暂停 · 打开 Mori 后继续发送")
   }
  }
  pendingShare?.let{shares.release(it.getStringExtra("shareTicket"))}
  pendingShare=null
  notice.clear()
  stopPreparation()
  disconnectTransfer()
  scope.cancel()
  super.onDestroy()
 }
}
