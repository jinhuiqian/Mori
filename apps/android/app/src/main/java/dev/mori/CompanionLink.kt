package dev.mori

import android.app.*
import android.content.*
import android.os.*
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject
import java.util.UUID
import kotlinx.coroutines.channels.Channel
import java.util.concurrent.atomic.AtomicLong
import javax.net.ssl.SSLSocket

internal const val SNAPSHOT_VERSION=2

data class CompanionStatus(
    val connected:Boolean=false,val sent:Int=0,val received:Int=0,val detected:Int=0,
    val message:String="等待连接",val capture:String="尚未检测复制",
    val historySync:Int=0,val todoSync:Int=0
){
    internal fun ready(historyVersion:Int,todoVersion:Int):CompanionStatus{
        val compatible = historyVersion == SNAPSHOT_VERSION && todoVersion == SNAPSHOT_VERSION
        val channel=MoriLink.syncStatus(true,if(compatible)1 else 0,false)
        return copy(connected=true,message=if(compatible)"互通已连接" else "同步需更新电脑",
            historySync=channel,todoSync=channel)
    }
    internal fun paused(history:Boolean):CompanionStatus{
        if(!connected)return this
        val paused=MoriLink.syncStatus(true,1,true)
        return if(history)copy(historySync=paused) else copy(todoSync=paused)
    }
}
object CompanionLink {
 val state=MutableStateFlow(CompanionStatus())
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
 private val generation=AtomicLong();private var job:Job?=null;private var lifetime:ReconnectSession?=null
 @Volatile private var socket:SSLSocket?=null
 @Volatile private var identity=""
 @Volatile private var libraryWork:LibraryWorkQueue?=null
 private var app:Context?=null
 private data class MirrorRequest(val id:String,val epoch:Long,val peer:String,val transport:SSLSocket,val result:CompletableDeferred<Unit>)
 @Volatile private var mirrorRequest:MirrorRequest?=null
 private val invitations=MirrorInvitations()
 suspend fun requestMirror(c:Context):String {
  val request=synchronized(this){
   val tls=socket
   if(mirrorRequest!=null||tls==null||tls.isClosed||!state.value.connected||identity.isEmpty()||runCatching{transferPeer(c)!=identity}.getOrDefault(true))throw BridgeFailure("mirror_offline","请等待电脑连接后重试。")
   MirrorRequest(UUID.randomUUID().toString().replace("-",""),generation.get(),identity,tls,CompletableDeferred()).also{
    if(!queue.offer(JSONObject().put("kind","mirror_start").put("request",it.id).put("at",System.currentTimeMillis())))
        throw BridgeFailure("mirror_offline","请等待电脑连接后重试。")
    mirrorRequest=it
   }
  }
  try {
   withTimeout(12000){request.result.await()}
   if(!valid(c,request.epoch,request.peer)||socket!==request.transport||
      !currentMirror(request.peer,request.id,""))
       throw BridgeFailure("mirror_changed","投屏请求已失效，请重新发起。")
   return request.id
  }
  catch(e:Exception){
   synchronized(this){
    if(request.epoch==generation.get() && socket===request.transport && e !is BridgeFailure)
        cancelMirrorRequest(request.id,request.peer)
   }
   throw e
  }
  finally{synchronized(this){if(mirrorRequest===request)mirrorRequest=null}}
 }
 @Synchronized fun cancelMirrorRequest(id:String,peer:String=identity){
  if(id.isEmpty()||peer.isEmpty()||peer!=identity)return
  if(invitations.close(peer,id,"") || mirrorRequest?.id==id)
   offer(JSONObject().put("kind","mirror_cancel").put("request",id))
 }
 @Synchronized internal fun currentMirror(peer:String,id:String,notice:String):Boolean {
  return peer==identity && state.value.connected && socket?.isClosed==false &&
    invitations.valid(peer,id,notice,SystemClock.elapsedRealtime())
 }
 @Synchronized internal fun finishMirrorConsent(peer:String,id:String,notice:String,started:Boolean){
  if(peer!=identity || !invitations.close(peer,id,notice)) return
  if(notice.isNotEmpty())clearMirrorNotice()
  if(!started)offer(JSONObject().put("kind","mirror_cancel").put("request",id).put("notice",notice))
 }
 private fun clearMirrorNotice(){
  runCatching{app?.getSystemService(NotificationManager::class.java)?.cancel(410)}
  if(state.value.message==MIRROR_MESSAGE)state.value=state.value.copy(message="已连接")
 }
 private fun disconnectedMirror(){
  if(invitations.clear()?.notice?.isNotEmpty()==true)clearMirrorNotice()
  lastRequest=0L
  val pending=mirrorRequest?:return
  mirrorRequest=null
  pending.result.completeExceptionally(BridgeFailure("mirror_changed","电脑连接已变化，请重新投屏。"))
 }
 @Synchronized private fun receiveMirrorRequest(c:Context,item:JSONObject,epoch:Long,peer:String,tls:SSLSocket){
  if(socket!==tls || generation.get()!=epoch || identity!=peer)return
  val id=item.optString("request")
  val notice=item.optString("notice")
  val pending=mirrorRequest?.takeIf{it.id==id && it.epoch==epoch && it.peer==peer && it.transport===tls}
  if(item.optString("kind")=="mirror_cancelled"){
   pending?.result?.completeExceptionally(MirrorInvitations.declined(item.optString("reason")))
   if(invitations.close(peer,id,notice) && notice.isNotEmpty())clearMirrorNotice()
   return
  }
  if(id.isEmpty()){
   notifyMirror(c,peer,notice)
  }else if(pending!=null && !pending.result.isCompleted && invitations.open(peer,id,"",SystemClock.elapsedRealtime())){
   pending.result.complete(Unit)
  }
 }
 private val main=Handler(Looper.getMainLooper())
 @Volatile private var queue=CompanionOutbox{runCatching{socket?.close()}}
 @Volatile private var clipboardDelivery:ClipboardDelivery?=null
 @Volatile private var clipboardWake:Channel<Unit>?=null
 @Volatile private var reliableClipboard=false
 @Volatile private var livePaste:LivePaste?=null
 private val desktopPaste=kotlinx.coroutines.flow.MutableStateFlow<Boolean?>(null)
 internal val pasteActive:kotlinx.coroutines.flow.StateFlow<Boolean?> get()=desktopPaste
 private fun acceptsPaste(item:JSONObject)=acceptsPaste(if(item.has("pasteEpoch"))item.optLong("pasteEpoch",-1) else null)
 private fun acceptsPaste(epoch:Long?):Boolean{
  val policy=livePaste
  return if(policy!=null)policy.accepts(epoch?:-1L) else epoch==null
 }
 private fun replacePaste(next:LivePaste){
  clipboardDelivery?.resetScope()
  queue.removeClipboard()
  lastId=""
  lastText=""
  recapturePending=false
  livePaste=next
  desktopPaste.value=next.active
 }
 @Volatile private var todoBlobs:TodoBlobs?=null
 internal fun syncState(c:Context,history:Boolean):Int{
    if(!connectedTo(c))return 0
    val current=state.value
    return if(!current.connected)0 else if(history)current.historySync else current.todoSync
 }
 internal fun todoStatus(c:Context)=when(syncState(c,false)){
  0 -> "离线 · 重连后同步"
  1 -> "请更新电脑以同步待办"
  2 -> "待办同步暂停，请检查两端存储后重新连接"
  else -> "与当前电脑同步"
 }
 internal fun historyStatus(c:Context)=when(syncState(c,true)){
  0 -> "离线 · 重连后同步"
  1 -> "请更新电脑以同步历史"
  2 -> "历史同步暂停，请检查两端存储后重新连接"
  else -> "与当前电脑同步"
 }
 @Volatile private var recapturePending=false
 private var historyClipAt=-1L;private var historyClipPeer=""
 @Volatile private var lastText="";@Volatile private var lastId="";private var lastRequest=0L
 fun enabled(c: Context) = ComputerAccess.allowed(c,ComputerAccess.CLIPBOARD)
 fun control(c: Context) = ComputerAccess.allowed(c, ComputerAccess.CONTROL)
 fun setEnabled(c: Context, value: Boolean): Boolean = synchronized(Bridge){
  val id=ComputerAccess.peer(c)
  if(!ComputerAccess.set(c,ComputerAccess.CLIPBOARD,value,id))return@synchronized false
  val posted=synchronized(this@CompanionLink) {
   val previous=livePaste
   if(previous==null || identity!=id || socket?.isClosed!=false || !state.value.connected)false
   else if(previous.allowed==value)true
   else {
    val next=previous.change(value)
    replacePaste(next)
    queue.offer(next.message())
   }
  }
  if(!posted)restart(c)
  true
 }
 fun setControl(c: Context, value: Boolean): Boolean {
  if (!ComputerAccess.set(c, ComputerAccess.CONTROL, value)) return false
  if (!value) {
   MoriAccessibilityService.current?.cancelPointer()
   MoriAccessibilityService.current?.revokeInputLease()
   c.stopService(Intent(c, MirrorService::class.java))
  }
  return true
 }
 @Synchronized fun start(c:Context){if(job?.isActive==true)return;app=c.applicationContext;val epoch=generation.incrementAndGet();val session=ReconnectSession();lifetime=session;job=scope.launch{run(c.applicationContext,epoch,session)}}
 @Synchronized fun stop(){generation.incrementAndGet();livePaste=null;desktopPaste.value=null;disconnectedMirror();todoBlobs?.close();todoBlobs=null;lifetime?.close();lifetime=null;libraryWork?.close();libraryWork=null;job?.cancel();job=null;try{socket?.close()}catch(_:Exception){};socket=null;queue.close();queue=CompanionOutbox{runCatching{socket?.close()}};clipboardDelivery?.clear();clipboardDelivery=null;recapturePending=false;clipboardWake?.close();clipboardWake=null;PhoneLibrary.reset();identity="";lastText="";state.value=state.value.copy(connected=false,message="互通已暂停")}
 fun restart(c:Context){stop();if((BackgroundSyncService.wanted(c)||ForegroundConnection.active)&&Bridge.paired(c))start(c)}
 @Synchronized private fun publish(epoch:Long,action:()->Unit):Boolean{
  if(!MoriLink.canPublish(lifetime!=null,epoch,generation.get()))return false
  action()
  return true
 }
 private fun valid(c:Context,epoch:Long,peer:String)=generation.get()==epoch&&Bridge.paired(c)&&runCatching{transferPeer(c)==peer}.getOrDefault(false)
 fun ready(c:Context)=enabled(c)&&livePaste?.active!=false&&state.value.connected&&identity.isNotEmpty()&&runCatching{identity==transferPeer(c)}.getOrDefault(false)&&!c.getSystemService(KeyguardManager::class.java).isKeyguardLocked
 internal fun connectedTo(c:Context)=state.value.connected&&socket?.isClosed==false&&identity.isNotEmpty()&&runCatching{identity==transferPeer(c)}.getOrDefault(false)
 internal fun cancelLibraryWork(){libraryWork?.cancelAll()}
 internal fun libraryChanged(){if(state.value.connected)offer(JSONObject().put("kind","library_invalidated"))}
 private fun offer(value:JSONObject){queue.offer(value)}
 fun canCapture(c:Context)=ready(c)||ClipboardHistory.canCapture(c)
 fun capture(c: Context, reason: String) {
  val permission=livePaste
  val epoch = Bridge.presentationGeneration.get()
  val peer = ComputerAccess.peer(c)
  if (peer.isEmpty() || !canCapture(c)) return
  try {
   val clip = c.getSystemService(ClipboardManager::class.java).primaryClip ?: run {
    state.value=state.value.copy(capture="系统暂未允许读取")
    return
   }
   if (clip.itemCount == 0) return
   val sensitive = clip.description.extras?.getBoolean("android.content.extra.IS_SENSITIVE",false)==true
   val text = clip.getItemAt(0).text?.toString().orEmpty()
   val at = clip.description.timestamp
   synchronized(Bridge) {
    if (Bridge.presentationGeneration.get()!=epoch || ComputerAccess.peer(c)!=peer || !canCapture(c)) return
    if (historyClipPeer!=peer || historyClipAt!=at) {
     ClipboardHistory.capture(c,text,sensitive)
     historyClipPeer=peer
     historyClipAt=at
    }
    if (permission!==livePaste || !ready(c) || (!sensitive && text==lastText && !recapturePending)) return
    recapturePending=false
    val delivery=clipboardDelivery?:return
    delivery.localChanged()
    queue.removeClipboard()
    if (sensitive || text.isEmpty() || text.length>16384 || text.contains('\u0000')) return
    lastText=text
    val packet=delivery.local(text,SystemClock.elapsedRealtime(),System.currentTimeMillis(),permission?.epoch?:0L)
    lastId=packet.id
    sendClipboardDue(c,delivery)
    if(reliableClipboard)clipboardWake?.trySend(Unit) else delivery.clear()
    state.value=state.value.copy(detected=state.value.detected+1,capture="$reason · 已读取")
   }
  } catch (_:Exception) {
   state.value=state.value.copy(capture="读取被系统限制")
  }
 }
 private fun sendClipboardDue(c:Context,delivery:ClipboardDelivery,target:CompanionOutbox=queue){
  if(clipboardDelivery!==delivery||queue!==target){delivery.clear();return}
  if(!ready(c)){delivery.clear();target.removeClipboard();return}
  val(packet,expired)=delivery.due(SystemClock.elapsedRealtime())
  if(expired.isNotEmpty()){target.removeClipboard();if(lastText==expired)lastText=""}
  if(packet!=null&&clipboardDelivery===delivery&&queue===target){
   val frame=JSONObject().put("kind","clipboard").put("id",packet.id).put("text",packet.text)
       .put("seq",packet.seq).put("at",packet.at)
   if(packet.epoch>0)frame.put("pasteEpoch",packet.epoch)
   if(acceptsPaste(frame))target.offer(frame)
  }
 }
 fun detected(){recapturePending=clipboardDelivery?.hasPending()==true;clipboardDelivery?.localChanged();queue.removeClipboard();state.value=state.value.copy(capture="检测到复制动作")}
 internal var testClipboardFailures=0
 @Volatile private var recoveryStage="idle"
 internal fun connectionDebug()="job=${job?.isActive}, stage=$recoveryStage"
 private suspend fun run(c:Context,epoch:Long,session:ReconnectSession){val retry=ReconnectBackoff();while(generation.get()==epoch&&currentCoroutineContext().isActive){val stamp=ReconnectWake.snapshot();try{
   recoveryStage="connecting"
   val workspace=Bridge.presentationGeneration.get()
   val attempt=session.ticket()
   val (pair,tls)=PeerConnector.open(c,LinkTiming.FirstReplyMs,session)
   val peer=transferPeer(pair)
   val permitted=ComputerAccess.allowed(c,ComputerAccess.CLIPBOARD,peer)
   tls.use{synchronized(this@CompanionLink){session.check();if(!valid(c,epoch,peer))return;socket=tls;identity=peer;queue.close();queue=CompanionOutbox{runCatching{tls.close()}}};Transport.write(tls,Transport.request(pair,"companion_watch"));Transport.write(tls,JSONObject().put("kind","hello").put("contentActions",true).put("clipboard",permitted).put("clipboardVersion",2).put("pasteControl",1).put("historyVersion",SNAPSHOT_VERSION).put("todoVersion",SNAPSHOT_VERSION).put("library",true).put("libraryVersion",5).put("phone",PhonePresence.describe(c)));
    val frames=MoriFrames(tls.inputStream)
    val readyReply=frames.next()
    Transport.requireOk(readyReply)
    tls.soTimeout=LinkTiming.CompanionIdleMs
    currentCoroutineContext().ensureActive()
    session.check(attempt)
    if(workspace!=Bridge.presentationGeneration.get()||!valid(c,epoch,peer)||socket!==tls)return
    if(!publish(epoch){
        reliableClipboard=readyReply.optInt("clipboardVersion")>=2
        livePaste=LivePaste.negotiated(readyReply,permitted)
        desktopPaste.value=livePaste?.active
        state.value=state.value.ready(readyReply.optInt("historyVersion"),readyReply.optInt("todoVersion"))
        recoveryStage="authenticated"
    })return
    retry.reset()
    ReconnectWake.signal()
    // Either authenticated watch can wake an active upload. A discovery
    // reply, an inactive computer and a stale session cannot wake it.
    if(readyReply.optString("reason")=="companion_ready"&&session.current(attempt)) {
        FileTransferService.peerReady(peer,workspace)
    }
    fun connected()=valid(c,epoch,peer)&&socket===tls&&!tls.isClosed
    val delivery=ClipboardDelivery(0);val retryWake=Channel<Unit>(Channel.CONFLATED);val outgoing:CompanionOutbox;synchronized(this@CompanionLink){session.check();if(!valid(c,epoch,peer))return;outgoing=queue;clipboardDelivery=delivery;clipboardWake=retryWake};coroutineScope{
     fun currentSync()=epoch==generation.get() && workspace==Bridge.presentationGeneration.get() && socket===tls && !tls.isClosed
     val compatible=readyReply.optInt("historyVersion")==SNAPSHOT_VERSION &&
         readyReply.optInt("todoVersion")==SNAPSHOT_VERSION
     val history=if(compatible)ClipboardHistoryExchange(ClipboardHistory.get(c,peer),::currentSync)else null
     val todos=if(compatible)TodoExchange(Todos.get(c,peer),::currentSync)else null
     val blobs=if(todos!=null)TodoBlobs(c,Todos.get(c,peer),todos){connected()}else null
     fun pauseChannel(historyChannel:Boolean){
         publish(epoch){if(currentSync())state.value=state.value.paused(historyChannel)}
     }
     history?.onPaused={pauseChannel(true)}
     todos?.onPaused={pauseChannel(false)}
     publish(epoch){todoBlobs=blobs}
     val blobWorker=blobs?.let{launch(Dispatchers.IO){it.run()}}
     val incoming=Channel<JSONObject>(Channel.CONFLATED)
     val applyClipboard = launch(Dispatchers.Main) {
      for (item in incoming) {
       val id=item.optString("id")
       val seq=item.optLong("seq")
       val status = synchronized(Bridge) {
        when {
         !connected() || !delivery.current(id,seq) -> "superseded"
         !ready(c)||!acceptsPaste(item) -> "disabled"
         kotlin.math.abs(System.currentTimeMillis()-item.optLong("at")) >= 15000 -> "expired"
         else -> {
          val text=item.optString("text")
          val previous=lastText
          lastText=text
          try {
           if(testClipboardFailures>0){testClipboardFailures--;throw IllegalStateException("test_busy")}
           if (!delivery.current(id,seq)) {
            lastText=previous
            "superseded"
           } else {
            c.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Mori",text))
            ClipboardHistory.capture(c,text)
            if(delivery.applied(id,seq))state.value=state.value.copy(received=state.value.received+1,message="电脑文本已同步")
            "applied"
           }
          } catch (_:Exception) {
           if(lastText==text)lastText=previous
           "busy"
          }
         }
        }
       }
       if(connected())outgoing.offer(JSONObject().put("kind","clipboard_ack").put("id",id)
         .put("ok",status=="applied").put("status",status))
      }
     }
     val retryClipboard=launch {
      for (ignored in retryWake) {
       while (connected()) {
        val wait = delivery.retryDelayMs(SystemClock.elapsedRealtime()) ?: break
        // A newer copy can have an earlier deadline. Recheck on a wake
        // instead of sleeping through it or polling every 100 ms.
        if (wait > 0) {
         val wake = withTimeoutOrNull(wait) { retryWake.receiveCatching() }
         if (wake != null) {
          if (wake.isClosed) return@launch
          continue
         }
        }
        if (connected() && delivery.hasPending()) sendClipboardDue(c,delivery,outgoing)
       }
      }
     }

     val mediaObserver=PhoneMediaObserver(c){revision->if(connected())outgoing.offer(JSONObject().put("kind","library_changed").put("revision",revision))}
     val library=LibraryWorkQueue(this,{request,cancel->val signal=CancellationSignal();cancel.onCancel{signal.cancel()};PhoneLibrary.handle(c,request,peer,signal){!cancel.cancelled&&connected()}},{response->if(connected())outgoing.offer(response)});publish(epoch){libraryWork=library}
     val sender=launch(Dispatchers.IO){
      var nextHeartbeat=SystemClock.elapsedRealtime()+LinkTiming.HeartbeatMs
      try{
       while(isActive&&connected()){
        val remaining=nextHeartbeat-SystemClock.elapsedRealtime()
        if(remaining<=0){
         Transport.write(tls,JSONObject().put("kind","ping").put("libraryRevision",PhoneLibrary.mediaRevision()).put("phone",PhonePresence.describe(c)))
         nextHeartbeat=SystemClock.elapsedRealtime()+LinkTiming.HeartbeatMs
         continue
        }
        history?.pump{outgoing.offer(it)};todos?.pump{outgoing.offer(it)}
        val item=outgoing.pollFrame(remaining)?:continue
        if(connected() && (!item.clipboard || acceptsPaste(item.pasteEpoch)&&ready(c)))item.writeTo(tls.outputStream)
       }
      }finally{runCatching{tls.close()}}
     }
     try{while(isActive&&connected()){val item=frames.next();if(!connected())break;if(item.optString("kind").startsWith("todo_")){todos?.receive(item){outgoing.offer(it)};continue};if(item.optString("kind").startsWith("history_")){history?.receive(item){outgoing.offer(it)};continue};when(item.optString("kind")){
      "paste_state"->synchronized(Bridge){
       if(connected())publish(epoch){
        val policy=livePaste
        if(policy!=null&&socket===tls&&identity==peer){
         val next=policy.observe(item)
         if(next!==policy)replacePaste(next)
        }
       }
      }
      "clipboard"->{
       val text=item.optString("text")
       val id=item.optString("id")
       if(text.isNotEmpty()&&text.length<=16384&&!text.contains('\u0000')&&id.length in 1..64&&kotlin.math.abs(System.currentTimeMillis()-item.optLong("at"))<15000){
        val seq=if(reliableClipboard)item.optLong("seq")else delivery.legacySequence()
        val decision=if(!acceptsPaste(item))"disabled"else delivery.receive(id,seq)
        if(decision=="apply")incoming.trySend(JSONObject(item.toString()).put("seq",seq))
        else outgoing.offer(JSONObject().put("kind","clipboard_ack").put("id",id).put("ok",decision=="applied").put("status",decision))
       }
      }
      "clipboard_ack"->{val id=item.optString("id");val status=item.optString("status").ifEmpty{if(item.optBoolean("ok"))"applied" else "busy"};val accepted=if(reliableClipboard)delivery.acknowledge(id,status)else id==lastId&&item.optBoolean("ok");if(!reliableClipboard&&!item.optBoolean("ok")&&id==lastId)lastText="";if(accepted){lastId="";state.value=state.value.copy(sent=state.value.sent+1,message="手机文本已送达")}}
      "codex_notice"->main.post{synchronized(Bridge){if(connected()){val result=CodexMessages.receiveStatus(c,item,peer);outgoing.offer(JSONObject().put("kind","codex_ack").put("id",item.optString("id")).put("status",result))}}}
      "library_media_open"->launch(Dispatchers.IO){PhoneLibrary.stream(c,item,peer){isActive&&connected()}}
      "library_request"->{if(!library.submit(item)&&connected())outgoing.offer(JSONObject().put("kind","library_result").put("id",item.optString("id")).put("ok",false).put("reason","busy"))}
      "content_action"->{
       val status=if(connected()) PhoneContentAction.show(c,item) else "disconnected"
       if(connected())outgoing.offer(JSONObject().put("kind","content_ack").put("id",item.optString("id")).put("status",status))
      }
      "library_watch"->mediaObserver.watch(item.optBoolean("active"))
      "library_cancel"->library.cancel(item.optString("id"))
      "library_setup"->main.post{if(connected())notifyLibrary(c,peer)}
      "mirror_request","mirror_cancelled"->main.post{if(connected())receiveMirrorRequest(c,item,epoch,peer,tls)}
     }}}finally{blobs?.close();blobWorker?.cancel();publish(epoch){if(todoBlobs===blobs)todoBlobs=null};delivery.clear();incoming.close();retryWake.close();applyClipboard.cancel();retryClipboard.cancel();mediaObserver.close();library.close();sender.cancel();publish(epoch){if(clipboardDelivery===delivery)clipboardDelivery=null;if(libraryWork===library)libraryWork=null;PhoneLibrary.reset()};runCatching{tls.close()};sender.join()}
    }
   }
  }catch(e:CancellationException){currentCoroutineContext().ensureActive();session.check();publish(epoch){recoveryStage="retry-inner-cancellation"}}catch(e:Exception){publish(epoch){recoveryStage="retry-${e.javaClass.simpleName}-${(e as? BridgeFailure)?.code}";state.value=state.value.copy(connected=false,message="等待电脑互通连接")}}
  finally{session.release();publish(epoch){livePaste=null;desktopPaste.value=null;disconnectedMirror();socket=null;identity="";queue.close();PhoneLibrary.reset();lastText="";lastId="";state.value=state.value.copy(connected=false)}}
  ReconnectWake.await(stamp,retry.take())
 }}
 private fun notifyLibrary(c: Context, peer: String) {
  val name = RememberedComputers.rows.value.firstOrNull { it.id == peer }?.name ?: "当前电脑"
  val request = Intent(c,MainActivity::class.java)
      .putExtra("openLibrary",true)
      .putExtra("libraryPeer",peer)
      .putExtra("libraryGeneration",Bridge.presentationGeneration.get())
  // This notification must not replace the ongoing screen-share stop action.
  val pending=PendingIntent.getActivity(c,422,request,PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_CANCEL_CURRENT)
  val alert=Notification.Builder(c,AlertChannels.librarySetup(c))
      .setSmallIcon(NotificationBrand.small(c)).setContentTitle("「$name」请求浏览手机文件")
      .setContentText("点按选择共享范围").setContentIntent(pending)
      .setVisibility(Notification.VISIBILITY_PRIVATE).setAutoCancel(true).build()
  c.getSystemService(NotificationManager::class.java).notify(422,alert)
 }
 private const val MIRROR_MESSAGE="请点投屏横幅，在系统弹窗中确认"
 private fun notifyMirror(c:Context,peer:String,remoteNotice:String){
  val now = SystemClock.elapsedRealtime()
  if (MirrorService.state.value.active || (remoteNotice.isEmpty() && lastRequest != 0L && now-lastRequest < 8000)) return
  val target = MirrorConsent(peer, Bridge.presentationGeneration.get(),
      control(c) && MoriAccessibilityService.current != null)
  if (!target.current(c)) return
  val name = RememberedComputers.rows.value.firstOrNull { it.id == peer }?.name ?: "已配对电脑"
  // Legacy desktops did not include a notice. Give their banner a local
  // identity so reconnects also invalidate it before Android confirmation.
  val notice=remoteNotice.ifEmpty{UUID.randomUUID().toString().replace("-","")}
  if(!invitations.open(peer,"",notice,now))return
  lastRequest = now
  val manager=c.getSystemService(NotificationManager::class.java)
  if(!manager.areNotificationsEnabled()){
    finishMirrorConsent(peer,"",notice,false)
    return
  }
  val channel=AlertChannels.mirrorRequests(c)
  if(manager.getNotificationChannel(channel)?.importance==NotificationManager.IMPORTANCE_NONE){
    finishMirrorConsent(peer,"",notice,false)
    return
  }
  val request = target.attach(Intent(c,CompanionActivity::class.java)
    .putExtra("mirror",true).putExtra("mirrorUntil",now+60000).putExtra("mirrorNotice",notice))
  val pending=PendingIntent.getActivity(c,410,request,PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_CANCEL_CURRENT)
  try {
   manager.notify(410,Notification.Builder(c,channel)
   .setSmallIcon(NotificationBrand.small(c)).setContentTitle("「$name」请求投屏")
   .setContentText(if(target.control)"点按确认共享，已允许此电脑使用键鼠" else "点按后在系统弹窗确认共享画面")
   .setCategory(Notification.CATEGORY_EVENT).setVisibility(Notification.VISIBILITY_PRIVATE)
   .setContentIntent(pending).setAutoCancel(true).setTimeoutAfter(60000).build())
   state.value=state.value.copy(message=MIRROR_MESSAGE)
  } catch(_:SecurityException) {
   finishMirrorConsent(peer,"",notice,false)
  }
 }
}
