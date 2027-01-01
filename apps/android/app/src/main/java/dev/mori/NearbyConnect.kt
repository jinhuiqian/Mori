package dev.mori
import android.content.Context
import android.os.SystemClock
import java.net.*
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.X509Certificate
import javax.net.ssl.*
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONObject

enum class NearbyScan { SEARCHING, EMPTY, OFFLINE, DIRECT }

data class NearbyState(val phase:String="idle",val peers:List<NearbyPeer> = emptyList(),val name:String="",val comparison:String="",val message:String="",val deadline:Long=0,val scan:NearbyScan=NearbyScan.SEARCHING)
internal data class NearbyPresentation(val revision:Long,val state:NearbyState)
private class NearbySession(val context:Context,val peer:NearbyPeer,val pin:String,val id:String,val nonce:String,val server:String,val deadline:Long){val comparison=NearbyProtocol.comparison(pin,nonce,server,id);override fun toString()="NearbySession(REDACTED)"}
object NearbyConnect {
 internal var discoveryOverride:((Context)->List<NearbyPeer>)?=null;private val mutable=MutableStateFlow(NearbyState());val state=mutable.asStateFlow()
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);private var work:Job?=null
 private var generation=0L;private var current:NearbySession?=null;private var consent:String?=null
 @Synchronized internal fun presentation()=NearbyPresentation(generation,mutable.value)
 @Synchronized internal fun chooseIfCurrent(c:Context,revision:Long,id:String):Boolean{
  if(generation!=revision)return false
  val peer=mutable.value.peers.firstOrNull{"${it.host}:${it.port}"==id}?:return false
  if(mutable.value.phase !in listOf("choose","scanning"))return false
  choose(c,peer);return true
 }
 @Synchronized internal fun confirmIfCurrent(revision:Long):Boolean{
  val s=current?:return false
  if(generation!=revision||mutable.value.phase!="confirm"||mutable.value.comparison!=s.comparison||
      SystemClock.elapsedRealtime()>=s.deadline)return false
  confirm();return true
 }
 @Synchronized internal fun retryIfCurrent(c:Context,revision:Long,additionalPorts:Set<Int>):Boolean {
  if(generation!=revision || mutable.value.phase=="done")return false
  stop()
  start(c,additionalPorts=additionalPorts)
  return true
 }
 @Synchronized internal fun probeHost(context:Context,revision:Long,host:String,udpPort:Int=32642,additionalPorts:Set<Int> = emptySet()):Boolean{
  val cleanHost=host.trim()
  if(generation!=revision||!DiscoveryProof.privateAddress(cleanHost))return false
  if(mutable.value.phase !in listOf("scanning","choose","error"))return false
  val c=context.applicationContext
  work?.cancel();val ticket=++generation;current=null;consent=null
  mutable.value=NearbyState("scanning",message="正在查找这台电脑…",scan=NearbyScan.DIRECT)
  work=scope.launch{try{
   if(discoveryOverride==null&&!PeerNetworkMonitor.available(c)){
    publish(ticket,NearbyState("error",message="请让两端连接同一 Wi-Fi，或让电脑连接手机热点。"))
    return@launch
   }
   val peers=discoveryOverride?.invoke(c)?.filter{it.host==cleanHost}?:discover(c,targets=setOf(cleanHost),udpPort=udpPort,additionalPorts=additionalPorts)
   ensureActive()
   val found=peers.firstOrNull()
   if(found!=null){
    synchronized(this@NearbyConnect){if(active(ticket))choose(c,found)}
   }else{
    publish(ticket,NearbyState("error",message="未能连上 $cleanHost，请确认电脑端已点「连接手机」，两端在同一网络。"))
   }
  }catch(e:CancellationException){throw e}catch(e:Exception){publish(ticket,NearbyState("error",message=message(e)))}}
  return true
 }
 private fun randomHex()=ByteArray(32).apply{SecureRandom().nextBytes(this)}.joinToString(""){"%02X".format(it)}
 @Synchronized private fun active(ticket:Long)=generation==ticket
 @Synchronized private fun publish(ticket:Long,value:NearbyState){if(generation==ticket)mutable.value=value}
 @Synchronized fun stop(){generation++;work?.cancel();work=null;val old=current;current=null;consent=null;mutable.value=NearbyState();if(old!=null)scope.launch{runCatching{exchange(old,"nearby_cancel")}}}
 @Synchronized fun start(context:Context,additionalPorts:Set<Int> = emptySet()){
  if(work?.isActive==true)return
  val c=context.applicationContext
  val ticket=++generation
  val searching=NearbyState("scanning",message="在电脑端打开「设备」→「连接手机」")
  mutable.value=searching
  work=scope.launch {
   val seen=linkedMapOf<String,Pair<NearbyPeer,Long>>()
   fun showResults(){
    publish(ticket,if(seen.isEmpty()) NearbyState("scanning",scan=NearbyScan.EMPTY,
      message="请保持电脑配对窗口打开，确认两端在同一网络。")
    else NearbyState("choose",peers=seen.values.map{it.first},message="点电脑名称连接"))
   }
   fun observe(peer:NearbyPeer){
    if(!active(ticket))return
    val key=peer.host+":"+peer.port
    val old=seen.put(key,peer to SystemClock.elapsedRealtime())
    // A valid first reply can be selected while other replies are still arriving.
    if(old?.first!=peer)showResults()
   }
   try {
    var online=true
    while(isActive&&active(ticket)){
     if(discoveryOverride==null&&!PeerNetworkMonitor.available(c)){
      if(online){
       seen.clear()
       publish(ticket,NearbyState("scanning",scan=NearbyScan.OFFLINE,
           message="连接同一 Wi-Fi，或让电脑连手机热点。"))
      }
      online=false
      delay(700)
      continue
     }
     if(!online){online=true;publish(ticket,searching)}
     val simulated=discoveryOverride
     if(simulated!=null)simulated(c).forEach(::observe)
     else discover(c,additionalPorts=additionalPorts,onFound=::observe)
     ensureActive()
     val now=SystemClock.elapsedRealtime()
     seen.entries.removeAll{now-it.value.second>12000}
     showResults()
     delay(3500)
    }
   }catch(e:CancellationException){throw e}
   catch(e:Exception){publish(ticket,NearbyState("error",message=message(e)))}
  }
 }
 @Synchronized fun choose(context:Context,peer:NearbyPeer){if(mutable.value.phase in listOf("connecting","confirm","waiting"))return;val c=context.applicationContext;val selectedGeneration=Bridge.presentationGeneration.get();work?.cancel();val ticket=++generation;current=null;consent=null;mutable.value=NearbyState("connecting",name=peer.name,message="正在请求连接")
  work=scope.launch{var session:NearbySession?=null;var saved=false;try{
   val nonce=randomHex();val (tls,pin)=bootstrap(c,peer);val first=tls.use{Transport.write(it,JSONObject().put("version",1).put("kind","nearby_begin").put("pairingMode","single").put("name",NearbyProtocol.clean("${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}")).put("nonce",nonce).put("phoneIdentity",phoneIdentity(c,pin)));Transport.read(it)};requireNearby(first)
   val id=first.optString("sessionId");val server=first.optString("serverNonce");if(!NearbyProtocol.hex(id)||!NearbyProtocol.hex(server)||first.optInt("expiresInSeconds") !in 1..120)throw BridgeFailure("PAIR_PROTOCOL","电脑配对响应异常，请重试。")
   val s=NearbySession(c,peer,pin,id,nonce,server,SystemClock.elapsedRealtime()+first.getInt("expiresInSeconds")*1000L);session=s;ensureActive();synchronized(this@NearbyConnect){if(!active(ticket))throw CancellationException();current=s}
   val simple=first.optString("pairingMode")=="single"
   synchronized(this@NearbyConnect) {
    if(!active(ticket)||current!==s)throw CancellationException()
    if(simple)consent=s.id
    publish(ticket,NearbyState(if(simple)"waiting"else"confirm",name=peer.name,
        comparison=if(simple)""else s.comparison,deadline=s.deadline,
        message=if(simple)"请在电脑上确认。连接后将同步待办、附件和普通剪贴板历史。"
            else "请核对电脑上的安全码。连接后将同步待办、附件和普通剪贴板历史。"))
   }
   var sent=false
   while(isActive&&active(ticket)){
    if(SystemClock.elapsedRealtime()>=s.deadline)throw BridgeFailure("PAIR_EXPIRED","本次配对已超时，请重新选择电脑。")
    val approved=synchronized(this@NearbyConnect){consent==s.id};val reply=if(approved&&!sent){exchange(s,"nearby_confirm").also{sent=true}}else exchange(s,"nearby_status")
    requireNearby(reply);if(reply.optString("sessionId")!=s.id||reply.optString("serverNonce")!=s.server)throw BridgeFailure("PAIR_PROTOCOL","配对会话已变化，请重新开始。")
    if(reply.optString("reason")=="pair_ready"){
     if(!sent||!approved||!reply.optBoolean("computerApproved")||!reply.optBoolean("phoneApproved")||reply.optString("pin")!=s.pin)throw BridgeFailure("PAIR_PROTOCOL","配对确认不完整，已停止连接。")
     val token=reply.optString("token");val port=reply.optInt("port");if(!NearbyProtocol.hex(token)||port!=peer.port)throw BridgeFailure("PAIR_PROTOCOL","配对凭据异常，请重试。")
     val uri="mori://pair?host=${peer.host}&port=$port&pin=${s.pin}&token=$token";val config=PairConfig.parse(uri)
     Transport.send(config,"","",false,ping=true,socket={Bridge.networkSocket(c,config.host)})
     ensureActive();synchronized(this@NearbyConnect){if(!active(ticket)||consent!=s.id)throw CancellationException();synchronized(Bridge){if(Bridge.presentationGeneration.get()!=selectedGeneration)throw BridgeFailure("PAIR_CHANGED","已切换连接设备，请重新发起配对。");Bridge.save(c,uri,peer.name)};saved=true;current=null}
     runCatching{exchange(s,"nearby_complete",config.token)};Bridge.send(c,ping=true)
     Diagnostics.record(c,"NEARBY_PAIR_SAVED");publish(ticket,NearbyState("done",name=peer.name,message="连接成功"));return@launch
    }
    if(approved&&!simple)publish(ticket,NearbyState("waiting",name=peer.name,
        comparison=s.comparison,deadline=s.deadline,message="等待电脑确认"))
    delay(800)
   }
  }catch(e:CancellationException){throw e}catch(e:Exception){publish(ticket,NearbyState("error",message=message(e)))}finally{if(!saved&&session!=null)withContext(NonCancellable){runCatching{exchange(session,"nearby_cancel")}}}}
 }
 @Synchronized fun confirm(){val s=current?:return;if(mutable.value.phase!="confirm")return;consent=s.id;mutable.value=mutable.value.copy(phase="waiting",message="等待电脑确认")}
 fun retry(c:Context){stop();start(c)}
 private fun message(e:Exception)=(e as? BridgeFailure)?.message?:"连接暂时中断，请保持两端同网后重试。"
 internal fun phoneIdentity(c:Context,pin:String):String? {
  val id=runCatching{android.provider.Settings.Secure.getString(c.contentResolver,android.provider.Settings.Secure.ANDROID_ID)}.getOrNull()
  return NearbyProtocol.phoneIdentity(id,pin)
 }
 private fun requireNearby(reply:JSONObject){if(reply.optBoolean("ok"))return;throw BridgeFailure("NEARBY",when(reply.optString("reason")){
  "pair_closed"->"请在电脑的「设备」页重新打开连接面板。";"pair_rejected","pair_cancelled"->"本次连接已取消。";"pair_expired"->"本次配对已超时，请重新选择电脑。";"pair_busy"->"电脑正在处理另一台手机的请求，请稍后重试。";"pair_rate"->"请求过于频繁，请稍后重试。";else->"配对未完成，请重新查找电脑。"})}
 private fun exchange(s:NearbySession,kind:String,token:String="0".repeat(64)):JSONObject {
  val config=PairConfig(s.peer.host,s.peer.port,s.pin,token)
  return Transport.open(config,socket={Bridge.networkSocket(s.context,config.host)},timeout=2500).use{Transport.write(it,Transport.request(config,kind).put("sessionId",s.id));Transport.read(it)}
 }
 // First contact conveys no saved token. The user comparison authenticates this
 // certificate; every subsequent request is pinned to it, even before consent.
 private fun bootstrap(c:Context,peer:NearbyPeer):Pair<SSLSocket,String>{
  if(!DiscoveryProof.privateAddress(peer.host))throw BridgeFailure("PAIR_ADDRESS","设备不在局域网内。")
  val raw=Bridge.networkSocket(c,peer.host);try{raw.connect(InetSocketAddress(peer.host,peer.port),2000);var pin=""
   val trust=object:X509TrustManager{override fun getAcceptedIssuers()=emptyArray<X509Certificate>();override fun checkClientTrusted(chain:Array<X509Certificate>,auth:String){throw java.security.cert.CertificateException()};override fun checkServerTrusted(chain:Array<X509Certificate>,auth:String){val leaf=chain.firstOrNull()?:throw java.security.cert.CertificateException();leaf.checkValidity();pin=MessageDigest.getInstance("SHA-256").digest(leaf.encoded).joinToString(""){"%02X".format(it)}}}
   val context=SSLContext.getInstance("TLS").apply{init(null,arrayOf(trust),SecureRandom())};val tls=context.socketFactory.createSocket(raw,peer.host,peer.port,true) as SSLSocket
   try{tls.soTimeout=2500;tls.startHandshake();if(!NearbyProtocol.hex(pin))throw java.security.cert.CertificateException();return tls to pin}catch(e:Exception){tls.close();throw e}
  }catch(e:Exception){raw.close();throw e}
 }
 internal fun discover(c:Context,targets:Set<String>?=null,udpPort:Int=32642,additionalPorts:Set<Int> = emptySet(),onFound:(NearbyPeer)->Unit={}):List<NearbyPeer>{
  val nonce=randomHex()
  val bytes=NearbyProtocol.query(nonce).toByteArray(Charsets.US_ASCII)
  val found=linkedMapOf<String,NearbyPeer>()
  LanDiscovery.exchange(c,bytes,setOf(udpPort)+additionalPorts,targets,1800,512,fallbackSubnetUnicastPort=if(targets==null)udpPort else null,hasMatch={found.isNotEmpty()}){host,payload->
   val peer=NearbyProtocol.parse(host,nonce,payload)?:return@exchange false
   if(found.put("$host:${peer.port}",peer)!=peer)onFound(peer)
   found.size>=8
  }
  return found.values.toList()
 }
}
