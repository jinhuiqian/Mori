package dev.mori
import android.content.Context
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import org.json.*
import javax.net.ssl.SSLSocket
import java.util.concurrent.ConcurrentHashMap
internal data class RememberedComputer(val id:String,val name:String,val uri:String){fun config()=PairConfig.parse(uri)}
internal object RememberedComputers {
 val rows=MutableStateFlow<List<RememberedComputer>>(emptyList());val active=MutableStateFlow("")
 private fun uri(p:PairConfig)="mori://pair?host=${p.host}&port=${p.port}&pin=${p.pin}&token=${p.token}"
 @Synchronized fun load(c:Context){val text=c.getSharedPreferences("bridge",0).getString("devices",null);rows.value=if(text==null)emptyList()else JSONArray(Bridge.unseal(text)).let{a->(0 until a.length()).map{val j=a.getJSONObject(it);val row=RememberedComputer(j.getString("id"),j.getString("name"),j.getString("uri"));require(row.id==transferPeer(row.config()));row}};active.value=if(Bridge.paired(c))transferPeer(c)else""}
 @Synchronized fun remember(c:Context,p:PairConfig,name:String=""){
  load(c)
  val entry=RememberedComputer(transferPeer(p),name,uri(p))
  val items=MoriComputers.prepare(rows.value,null,entry,MoriComputers.PAIR).rows
  if(items!=rows.value)save(c,items)
 }
 private fun save(c:Context,items:List<RememberedComputer>,selectedUri:String?=null){
  val editor=c.getSharedPreferences("bridge",0).edit().putString("devices",Bridge.seal(MoriComputers.encode(items)))
  if(selectedUri!=null)editor.putString("pair",Bridge.seal(selectedUri))
  check(editor.commit())
  rows.value=items
  active.value=if(Bridge.paired(c))transferPeer(c)else""
 }
 private val confirmation=Any()
 @Volatile private var selectionEpoch=0L
 @Volatile private var takeover:MoriComputers.Takeover?=null

 // Bridge serializes pairing, address updates and selection. Do not hold
 // the registry monitor while stopping the old workspace's services.
 fun activate(c:Context,prior:PairConfig?,target:RememberedComputer,mode:Int,
              allowed:()->Boolean,retire:()->Unit):Boolean{
  load(c)
  val previous=prior?.let{RememberedComputer(transferPeer(it),"已配对电脑",uri(it))}
  val old=rows.value
  val change=MoriComputers.prepare(old,previous,target,mode)
  check(transferPeer(change.selected.config())==target.id)
  val prefs=c.getSharedPreferences("bridge",0)
  val editor=MoriComputers.stage(prefs.edit(),change,old,seal=Bridge::seal)
  if(!allowed())throw CancellationException("selection_expired")
  if(mode==MoriComputers.REMOTE && change.switch && previous!=null &&
       !WorkspaceMemory.canLeaveForRemote(previous.id,Bridge.presentationGeneration.get())) {
   throw BridgeFailure("PHONE_BUSY","请先完成手机上的操作。")
  }
  if(mode==MoriComputers.LOCAL&&change.switch)DevicePresence.stop()
  if(change.switch)retire()
  synchronized(this){
   check(editor.commit())
   selectionEpoch++
   takeover=if(change.pending)MoriComputers.Takeover(change.selected.id,selectionEpoch,android.os.SystemClock.elapsedRealtime()) else null
   rows.value=change.rows
   active.value=change.selected.id
  }
  return change.switch
 }
 fun renameKnown(c:Context,id:String,name:String)=observed(c,id,name,null,null){true}
 @Synchronized fun refreshAddress(c:Context,p:PairConfig):Boolean{
  load(c)
  val old=rows.value
  val target=RememberedComputer(transferPeer(p),"",uri(p))
  if(target.id!=active.value)return false
  val change=MoriComputers.prepare(old,null,target,MoriComputers.PAIR)
  val editor=c.getSharedPreferences("bridge",0).edit()
  if(!MoriComputers.stage(editor,change,old,true,Bridge::seal).commit())return false
  rows.value=change.rows
  return true
 }
 fun observed(c:Context,id:String,name:String,previousUri:String?,endpoint:PairConfig?,current:()->Boolean){
  synchronized(Bridge){synchronized(this){
  if(!current())return
  load(c)
  val prior=rows.value.firstOrNull{it.id==id}?:return
  if(endpoint!=null&&transferPeer(endpoint)!=id)return
  // A newer discovery may already have committed another address.
  val address=if(endpoint!=null&&(previousUri==null||prior.uri==previousUri))uri(endpoint) else prior.uri
  val label=if(name.isBlank())prior.name else NearbyProtocol.clean(name).ifBlank{prior.name}
  val next=prior.copy(uri=address,name=label)
  if(next!=prior){
   // The TLS device_watch has authenticated this endpoint. Commit the
   // active route and the remembered one together, preserving selectPending.
   val updateActive=address!=prior.uri&&id==active.value&&Bridge.config(c)==prior.config()
   if(current())save(c,rows.value.map{if(it.id==id)next else it},if(updateActive)address else null)
  }
  }}
 }
 suspend fun select(c:Context,id:String,remote:Boolean=false,allowed:()->Boolean={true})=withContext(Dispatchers.IO){
  load(c)
  val row=rows.value.firstOrNull{it.id==id}?:throw BridgeFailure("DEVICE_MISSING","设备已不在列表中")
  val shouldWake=id!=active.value||!Bridge.state.value.verified
  try{
   Bridge.commitDeviceSelection(c,id,row.uri,row.name,remote,allowed)
   if(!remote)completeSelection(c)
   if(shouldWake && active.value==id){
    // The new computer may already have accepted the first file during
    // completeSelection. Never tear down that connection to retire the old one.
    FileTransferService.networkChanged(available=true,closeOld=FileTransferService.outgoingBatch.peer!=id)
   }
  }finally{
   // Bridge already replaced the watch when the workspace changed.
   // Restarting it here interrupts the new phone's first file transfer.
   if(ForegroundConnection.active||BackgroundSyncService.running.value){
    if(!remote)DevicePresence.start(c)
    UpdateManager.startWatch(c)
    CompanionLink.start(c)
    if(shouldWake)ReconnectWake.signal()
   }
  }
 }

 private fun sendSelection(c:Context,id:String,session:ReconnectSession?,current:()->Boolean){
  if(!current())throw CancellationException("selection_expired")
  val(pair,tls)=PeerConnector.open(c,5000,session)
  tls.use{
   if(transferPeer(pair)!=id||!current())throw BridgeFailure("PAIR_CHANGED","设备已切换")
   Transport.write(it,Transport.request(pair,"device_select"))
   Transport.requireOk(Transport.read(it))
  }
 }

 // Only a tap on the inactive computer can request this. It must never
 // persist a pending selection or switch the desktop later while unattended.
 fun requestCurrentPhone(c:Context,id:String,allowed:()->Boolean){
  synchronized(confirmation){
   fun current()=allowed()&&active.value==id
   if(!current())throw CancellationException("selection_expired")
   val state=UpdateManager.connection
   if(state.canRequestPhone(id,Bridge.presentationGeneration.get())){
    sendSelection(c,id,null,::current)
   }
   if(current())ReconnectWake.signal()
  }
 }

 fun completeSelection(c:Context,session:ReconnectSession?=null){
  val (choice,gesture)=synchronized(this){selectionEpoch to takeover}
  synchronized(confirmation){
  if(choice!=selectionEpoch)return
  val prefs=c.getSharedPreferences("bridge",0)
  val generation=Bridge.presentationGeneration.get()
  val ticket=session?.ticket()
  val id=prefs.getString("selectPending",null)?:return
  fun recent()=gesture?.current(id,choice,android.os.SystemClock.elapsedRealtime())==true
  if(id!=active.value || !recent()){
   synchronized(Bridge){
    if(choice==selectionEpoch && prefs.getString("selectPending",null)==id)
        prefs.edit().remove("selectPending").apply()
   }
   return
  }
  fun current()=recent() && MoriComputers.stillCurrent(choice,selectionEpoch,generation,
   Bridge.presentationGeneration.get(),active.value==id,ticket==null||session?.current(ticket)==true)
  sendSelection(c,id,session,::current)
  synchronized(Bridge){
   if(current()&&prefs.getString("selectPending",null)==id)check(prefs.edit().remove("selectPending").commit())
  }
  }
 }
 @Synchronized fun forgetAll(c:Context){
  check(c.getSharedPreferences("bridge",0).edit().remove("pair").remove("devices").remove("selectPending").commit())
  selectionEpoch++
  takeover=null
  rows.value=emptyList()
  active.value=""
 }
}
internal object DevicePresence {
 val online=MutableStateFlow<Map<String,Boolean>>(emptyMap());private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);@Volatile private var generation=0L;private var work:Job?=null;private var watched=setOf<String>();private val sockets=ConcurrentHashMap<String,ReconnectSession>();private val seenRequests=ConcurrentHashMap<String,String>()
 @Synchronized private fun publish(ticket:Long,action:()->Unit){
  if(MoriLink.canPublish(work!=null,ticket,generation))action()
 }
 @Synchronized fun stop(){generation++;work?.cancel();work=null;sockets.values.forEach{runCatching{it.close()}};sockets.clear();online.value=emptyMap()}
 @Synchronized fun refresh(c:Context){if(work?.isActive==true&&watched==RememberedComputers.rows.value.map{it.id}.toSet())return;restart(c)}
 @Synchronized fun start(c:Context){if(work?.isActive==true)return;restart(c)}
 fun networkChanged(before:PeerLanSnapshot,updated:PeerLanSnapshot){
  RememberedComputers.rows.value.forEach{row->
   val host=runCatching{row.config().host}.getOrNull()?:return@forEach
   if(before.pathChanged(host,updated))sockets[row.id]?.release()
  }
 }
 @Synchronized fun restart(context: Context) {
  stop()
  val c = context.applicationContext
  RememberedComputers.load(c)
  if (!BackgroundSyncService.running.value && !ForegroundConnection.active) return
  val ticket = generation
  val peers = RememberedComputers.rows.value
  watched = peers.map { it.id }.toSet()
  seenRequests.keys.retainAll(watched)
  work = scope.launch {
   supervisorScope {
    for (peer in peers) launch { watch(c, peer.id, ticket) }
   }
  }
 }

 private suspend fun watch(c: Context, peer: String, ticket: Long) {
  val session = ReconnectSession()
  synchronized(this) {
   if (generation != ticket) return
   sockets[peer] = session
  }
  val retry = ReconnectBackoff()
  val presence=MoriPresence()
  try {
   while (currentCoroutineContext().isActive) {
    val stamp = ReconnectWake.snapshot()
    val attempt = session.ticket()
    var tls: SSLSocket? = null
    try {
     val prior=RememberedComputers.rows.value.firstOrNull { it.id == peer }?:break
     val original=prior.config()
     var config=original
     fun connect(): SSLSocket = Transport.open(config, {
      session.track(Bridge.networkSocket(c,config.host), attempt)
     }, LinkTiming.FirstReplyMs).let { session.track(it, attempt) }
     tls = try {
      connect()
     } catch (error: Exception) {
      session.check(attempt)
      val found = PeerConnector.discover(c, config).firstOrNull() ?: throw error
      session.check(attempt)
      config = found
      connect()
     }
     session.check(attempt)
     Transport.write(tls, Transport.request(config, "device_watch")
       .put("phoneIdentity", NearbyConnect.phoneIdentity(c,config.pin)))
     var first=true
     val frames=MoriFrames(tls.inputStream,short=true)
     fun current()=MoriLink.canPublish(sockets[peer]===session&&session.current(attempt),ticket,generation)
     while(currentCoroutineContext().isActive){
      val reply=frames.next()
      currentCoroutineContext().ensureActive()
      session.check(attempt)
      Transport.requireOk(reply)
      val name=reply.optString("computerName").takeIf{it.isNotBlank()}?.let{NearbyProtocol.clean(it)}.orEmpty()
      val requestId=reply.optString("selectRequest")
      val known=RememberedComputers.rows.value.firstOrNull{it.id==peer}?:return
      val actions=presence.reply(sockets[peer]===session,ticket,generation,first,
       peer==RememberedComputers.active.value,reply.optBoolean("selected",true),
       reply.optString("retryRequest"),requestId,seenRequests[peer],
       name.isNotBlank()&&name!=known.name,config!=original)
      if(actions and MoriPresence.ONLINE==0)return
      retry.reset()
      if(first)tls.soTimeout=LinkTiming.WatchIdleMs
      if(actions and MoriPresence.SAVE!=0)
       RememberedComputers.observed(c,peer,name,prior.uri,if(first)config else null,::current)
      first=false
      publish(ticket){
       if(current()){
        if(online.value[peer]!=true)online.update{it+(peer to true)}
        if(peer==RememberedComputers.active.value){
         if(actions and MoriPresence.INACTIVE!=0)PeerConnector.inactive()
         if(actions and MoriPresence.WAKE!=0)ReconnectWake.signal()
        }
       }
      }
      if(actions and MoriPresence.SELECT!=0&&current()&&seenRequests.put(peer,requestId)!=requestId){
       var deferred=false
       try {
        deferred=try {
         RememberedComputers.select(c, peer, true) {
          MoriLink.canPublish(session.current(attempt), ticket, generation)
         }
         false
        } catch (failure:BridgeFailure) {
         if(failure.code!="PHONE_BUSY")throw failure
         true
        }
        // Selection itself can replace the watcher. Its authenticated
        // acknowledgement still belongs to the original requesting peer.
        Transport.open(config, { Bridge.networkSocket(c,config.host) }, 5000).use { ack ->
         Transport.write(ack, Transport.request(config, "device_ack").put("selectionTicket", requestId).put("deferred",deferred))
         Transport.requireOk(Transport.read(ack))
        }
       } catch (error: Exception) {
        // A lost acknowledgement must not turn a declined handoff into
        // an automatic switch after the user finishes editing.
        if(!deferred)seenRequests.remove(peer,requestId)
        throw error
       }
      }
     }
    } catch (e: CancellationException) {
     throw e
    } catch (_: Exception) {
     // The finally block publishes offline exactly once for this generation.
    } finally {
     tls?.let { runCatching { it.close() } }
     session.release(attempt)
     publish(ticket) { online.update { it + (peer to false) } }
    }
    ReconnectWake.await(stamp, retry.take())
   }
  } finally {
   session.close()
   sockets.remove(peer, session)
  }
 }
}
