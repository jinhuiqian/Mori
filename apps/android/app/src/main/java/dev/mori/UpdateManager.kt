package dev.mori
import android.content.Context
import android.content.pm.PackageManager
import android.os.PowerManager
import java.io.File
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

data class UpdateState(val available:UpdateManifest?=null,val status:String="从已配对电脑获取更新",val progress:Int=0,val downloading:Boolean=false,val ready:Boolean=false)
object UpdateManager {
 private val mutable=MutableStateFlow(UpdateState());val state=mutable.asStateFlow()
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);private var watch:Job?=null
 private var lifetime:ReconnectSession?=null
 internal val watchStatus=MutableStateFlow(PeerLink())
 internal var connection:PeerLink
  get()=watchStatus.value
  private set(value){watchStatus.value=value}
 @Synchronized private fun connection(session:ReconnectSession,peer:String,epoch:Long,ready:Boolean,error:String=""):Boolean {
  if(!MoriLink.canPublish(lifetime===session,epoch,Bridge.presentationGeneration.get()))return false
  val arrived=ready&&!connection.connected
  connection=PeerLink(peer,epoch,ready,error)
  if(arrived){
   ReconnectWake.signal()
   FileTransferService.peerReady(peer,epoch)
  }
  if(ready)PeerConnector.connected()else if(error=="DEVICE_INACTIVE")PeerConnector.inactive()else if(error=="WIFI_REQUIRED")PeerConnector.wifiLost()else PeerConnector.waiting()
  return true
 }
 private val downloading=AtomicBoolean(false);private val fileGate=Any()
 fun installed(c:Context)=c.packageManager.getPackageInfo(c.packageName,0).longVersionCode
 fun version(c:Context)=c.packageManager.getPackageInfo(c.packageName,0).versionName?:""
 fun file(c:Context)=File(c.cacheDir,"updates/latest.apk")
 @Synchronized fun stopWatch(){FileReceiveManager.stop();watch?.cancel();watch=null;lifetime?.close();lifetime=null;if(connection.connected)PeerConnector.waiting();connection=PeerLink()}
 @Synchronized fun restartWatch(c:Context){stopWatch();mutable.value=UpdateState();if(BackgroundSyncService.running.value||ForegroundConnection.active)startWatch(c)}
 @Synchronized fun startWatch(context:Context){if(watch?.isActive==true)return;val c=context.applicationContext
  if(!Bridge.paired(c))return
  val session=ReconnectSession();lifetime=session;val epoch=Bridge.presentationGeneration.get();val peer=runCatching{transferPeer(c)}.getOrDefault("");connection=PeerLink(peer,epoch)
  watch=scope.launch{
   val retry=ReconnectBackoff()
   while(isActive){
    val stamp=ReconnectWake.snapshot()
    val attempt=session.ticket()
    fun current()=session.current(attempt)&&epoch==Bridge.presentationGeneration.get()&&
     peer==runCatching{transferPeer(c)}.getOrDefault("")
    try{
     RememberedComputers.completeSelection(c,session)
     ensureActive()
     session.check(attempt)
     val(config,opened)=PeerConnector.open(c,LinkTiming.FirstReplyMs,session)
     opened.use{tls->
      ensureActive()
      if(!current()||transferPeer(config)!=peer)throw CancellationException("selection_changed")
      Transport.write(tls,Transport.request(config,"update_watch").put("fileOfferVersion",2))
      val frames=MoriFrames(tls.inputStream,short=true)
      while(isActive){
       val message=frames.next()
       ensureActive()
       session.check(attempt)
       if(!current())throw CancellationException("selection_changed")
       Transport.requireOk(message)
       if(tls.soTimeout!=LinkTiming.WatchIdleMs)tls.soTimeout=LinkTiming.WatchIdleMs
       if(!connection(session,peer,epoch,true))throw CancellationException("replaced")
       retry.reset()
       val files=message.optJSONArray("files")
       FileReceiveManager.confirmReceipts(c,files?.optJSONObject(0)?.optString("id"))
       FileReceiveManager.cancelOffers(c,message.optJSONArray("cancelledFiles"),config)
       FileReceiveManager.offer(c,files,config)
       FileTransferService.resumePending(c)
       // Old PCs may include a release in every file-offer heartbeat.
       // Only a reply to an explicit update_check may change update state.
      }
     }
    }catch(e:CancellationException){
     ensureActive()
     if(epoch!=Bridge.presentationGeneration.get())break
     session.check()
    }catch(e:Exception){
     if(!isActive||epoch!=Bridge.presentationGeneration.get())break
     session.check()
     connection(session,peer,epoch,false,(e as? BridgeFailure)?.code?:"unreachable")
    }finally{
     session.release(attempt)
     if(connection.connected)connection(session,peer,epoch,false)
    }
    ReconnectWake.await(stamp,retry.take())
   }
  }
 }
 private fun signatures(info:android.content.pm.PackageInfo)=info.signingInfo?.apkContentsSigners?.map{MessageDigest.getInstance("SHA-256").digest(it.toByteArray()).joinToString(""){b->"%02X".format(b)}}?.toSet()?:emptySet()
 internal fun accept(c:Context,reply:org.json.JSONObject){
  if(reply.optString("reason")!="update"||downloading.get())return
  val info=reply.optJSONObject("release")?.let{
   try{UpdateManifest.parse(it)}catch(_:BridgeFailure){
    if(mutable.value.available==null)mutable.value=UpdateState(status="更新信息无效，请重新检查。")
    return
   }
  }
  when(MoriUpdates.decision(installed(c),mutable.value,info)){
   0->return
   1->{mutable.value=UpdateState(status="电脑暂未提供更新包");return}
   2->{mutable.value=UpdateState(status="已是最新版");return}
   3->{
    checkNotNull(info)
    if(info.signerSha256!=null){
     val installedPackage=c.packageManager.getPackageInfo(c.packageName,PackageManager.GET_SIGNING_CERTIFICATES)
     if(!info.matchesSigner(signatures(installedPackage))){
      if(!mutable.value.ready)mutable.value=UpdateState(status="更新包签名不同，请使用原安装渠道更新，无需卸载。")
      return
     }
    }
    // The update row already shows the available version and size.
    mutable.value=UpdateState(info,"")
   }
  }
 }
 // This is the existing private channel's public certificate fingerprint,
 // shared with scripts/signing.ps1. Keep those installations on LAN updates.
 fun usesPrivateChannel(c:Context):Boolean {
  val pkg=c.packageManager.getPackageInfo(c.packageName,PackageManager.GET_SIGNING_CERTIFICATES)
  return "61EB3127792656EECA14B426695122A9F2345157CEAA28B8EBA0DB227523DA70" in signatures(pkg)
 }
 suspend fun check(c:Context,allowed:()->Boolean={true}):Boolean=withContext(Dispatchers.IO){
  val epoch=Bridge.presentationGeneration.get()
  fun valid()=allowed()&&epoch==Bridge.presentationGeneration.get()
  try{
  if(!valid())return@withContext false
  val (config,opened)=PeerConnector.open(c,15000);opened.use{tls->Transport.write(tls,Transport.request(config,"update_check"));val reply=Transport.read(tls);Transport.requireOk(reply);synchronized(Bridge){if(!valid()||transferPeer(config)!=transferPeer(c))return@withContext false;accept(c,reply)}};true
 }catch(e:Exception){synchronized(Bridge){if(valid())mutable.value=mutable.value.copy(status=(e as? BridgeFailure)?.message?:"无法检查更新，请确认电脑在线且两端同网。")};false}}
 fun cleanupInstalled(c:Context)=synchronized(fileGate){
  runCatching{MoriUpdates.cleanup(c.cacheDir,installed(c))}
  Unit
 }
 fun restoreReady(c:Context,allowed:()->Boolean={true}):UpdateManifest?{
  val epoch=Bridge.presentationGeneration.get()
  fun guard(){
   if(!allowed()||epoch!=Bridge.presentationGeneration.get()||downloading.get())
    throw CancellationException("selection_changed")
  }
  return try{
   guard()
   val m=MoriUpdates.read(c.cacheDir)?:return null
   verify(c,file(c),m,::guard)
   synchronized(Bridge){
    guard()
    if((mutable.value.available?.versionCode?:0L)>m.versionCode||MoriUpdates.read(c.cacheDir)!=m)return null
    mutable.value=UpdateState(m,"更新包已校验，等待系统安装确认",100,false,true)
   }
   m
  }catch(_:Exception){null}
 }
 fun verify(c:Context,path:File,m:UpdateManifest,guard:()->Unit={}){
  guard()
  if(path.length()!=m.sizeBytes)throw BridgeFailure("UPDATE_SIZE","更新包不完整，请重新下载。")
  val hash=path.inputStream().use{MoriStream.hash(it,m.sizeBytes,guard=guard)}
  guard()
  if(hash!=m.sha256)throw BridgeFailure("UPDATE_HASH","更新包校验失败，已阻止安装。")
  val flags=PackageManager.GET_SIGNING_CERTIFICATES
  val archive=c.packageManager.getPackageArchiveInfo(path.absolutePath,flags)?:throw BridgeFailure("UPDATE_APK","无法识别更新包。")
  val current=c.packageManager.getPackageInfo(c.packageName,flags)
  if(m.packageName!=c.packageName||archive.packageName!=m.packageName||archive.versionName!=m.versionName||archive.longVersionCode!=m.versionCode||archive.longVersionCode<=current.longVersionCode)throw BridgeFailure("UPDATE_VERSION","包名或版本不匹配，已阻止安装。")
  val known=signatures(current);if(known.isEmpty()||!m.matchesSigner(known)||known!=signatures(archive))throw BridgeFailure("UPDATE_SIGNER","更新包签名与已安装版本不同，已阻止安装。")
 }
 suspend fun download(c:Context,expectedHash:String?=null,allowed:()->Boolean={true}):Boolean=withContext(Dispatchers.IO){
  if(!downloading.compareAndSet(false,true))return@withContext false
  val epoch=Bridge.presentationGeneration.get();val context=currentCoroutineContext()
  fun guard(){context.ensureActive();if(!allowed()||epoch!=Bridge.presentationGeneration.get())throw CancellationException("selection_changed")}
  fun publish(change:(UpdateState)->UpdateState)=synchronized(Bridge){guard();mutable.value=change(mutable.value)}
  var staged:File?=null
  var lock:PowerManager.WakeLock?=null
  try{
   guard()
   val m=mutable.value.available?:throw BridgeFailure("NO_UPDATE","请先检查更新。")
   if(expectedHash!=null&&m.sha256!=expectedHash)throw BridgeFailure("UPDATE_CHANGED","电脑更新包已变化，请重新检查更新。")
   val partial=synchronized(fileGate){MoriUpdates.prepare(c.cacheDir)}
   staged=partial
   publish{it.copy(downloading=true,ready=false,progress=0,status="正在从电脑下载…")}
   lock=c.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"Mori:update")
   lock.acquire(120000)
   val (config,opened)=PeerConnector.open(c,15000)
   opened.use{tls->guard();Transport.write(tls,Transport.request(config,"update_download").put("updateHash",m.sha256));val ack=Transport.read(tls);Transport.requireOk(ack);guard()
    if(ack.optString("reason")!="download"||ack.optLong("sizeBytes")!=m.sizeBytes)throw BridgeFailure("UPDATE_CHANGED","电脑更新包已变化，请重新检查更新。")
    val started=System.nanoTime()
    fun checkTransfer(){
     guard()
     if(System.nanoTime()-started>120_000_000_000L)throw BridgeFailure("UPDATE_TIMEOUT","下载超时，请重试。")
    }
    try{
     partial.outputStream().use{out->
      MoriStream.download(tls.inputStream,out,m.sizeBytes,::checkTransfer){n->publish{it.copy(progress=n)}}
      out.fd.sync()
     }
    }catch(_:java.io.EOFException){throw BridgeFailure("UPDATE_INCOMPLETE","下载中断，请重试。")}
   }
   publish{it.copy(status="正在校验更新包…")}
   verify(c,partial,m,::guard)
   synchronized(Bridge){
    guard()
    synchronized(fileGate){MoriUpdates.commit(c.cacheDir,m,installed(c))}
    mutable.value=UpdateState(m,"更新包已校验，等待系统安装确认",100,false,true)
   }
   true
  }catch(e:Exception){staged?.delete();synchronized(Bridge){if(epoch==Bridge.presentationGeneration.get())mutable.value=mutable.value.copy(downloading=false,ready=false,status=(e as? BridgeFailure)?.message?:if(e is CancellationException)"下载已暂停，请重新下载。"else"更新下载失败，请保持电脑在线后重试。")};false}
  finally{
   downloading.set(false)
   lock?.let{if(it.isHeld)runCatching{it.release()}}
  }
 }
}
