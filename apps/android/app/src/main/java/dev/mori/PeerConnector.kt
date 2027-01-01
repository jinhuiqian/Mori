package dev.mori
import android.content.Context
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import javax.net.ssl.SSLSocket
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
data class PeerStatus(val title:String="",val detail:String="")
// Share only concurrent requests, never a cached endpoint. A network change
// retires the previous generation even if a UDP reply is still in flight.
internal class PeerLookups {
    private val network = AtomicLong()
    private val pending = ConcurrentHashMap<Pair<String,Long>, FutureTask<List<PairConfig>>>()

    fun invalidate() { network.incrementAndGet() }

    fun find(pair: PairConfig, discover: () -> List<PairConfig>): List<PairConfig> {
        val key = pair.identity to network.get()
        val task = FutureTask { discover() }
        val existing = pending.putIfAbsent(key,task)
        try {
            if (existing == null) task.run()
            val result = (existing ?: task).get(3,TimeUnit.SECONDS)
            if (key.second != network.get()) throw java.io.IOException("network_changed")
            return result.filter { it.pin == pair.pin && it.token == pair.token }
        } catch (e: ExecutionException) {
            throw e.cause ?: e
        } finally {
            if (existing == null) pending.remove(key,task)
        }
    }
}
object PeerConnector {
 internal val lookups=PeerLookups()
 private val mutable=MutableStateFlow(PeerStatus());val state=mutable.asStateFlow()
 fun connected(){mutable.value=PeerStatus("已连接电脑","局域网同步已就绪");Bridge.connectionReady()}
 fun waiting(){mutable.value=PeerStatus("等待电脑上线","保持两端同网，后台会自动寻找已配对电脑。");Bridge.connectionWaiting()}
 fun inactive(){mutable.value=PeerStatus("未选中此手机","在电脑的设备菜单切换后继续同步");Bridge.connectionInactive()}
 fun wifiLost(){mutable.value=PeerStatus("局域网已断开","恢复 Wi-Fi 或手机热点连接后会自动重连");Bridge.offline()}
 fun reset(){mutable.value=PeerStatus()}
 internal fun open(c:Context,timeout:Int=2500,session:ReconnectSession?=null,finder:(Context,PairConfig)->List<PairConfig> = {ctx,pair->discover(ctx,pair)}):Pair<PairConfig,SSLSocket>{
  val ticket=session?.ticket()?:-1L
  val pair=Bridge.config(c)
  fun connect(target:PairConfig):SSLSocket {
   session?.check(ticket)
   return Transport.open(target,{
    val raw=Bridge.networkSocket(c,target.host)
    session?.track(raw,ticket)?:raw
   },timeout).let{session?.track(it,ticket)?:it}
  }
  val refused=try{
   return pair to connect(pair)
  }catch(e:kotlinx.coroutines.CancellationException){throw e}
   catch(e:BridgeFailure){if(e.code=="WIFI_REQUIRED"){if(session==null)wifiLost();throw e};false}
   catch(e:Exception){e is java.net.ConnectException}
  if(session==null){mutable.value=PeerStatus("正在寻找电脑","正在局域网内查找已配对电脑，不需要重新配对。");Bridge.peerState(mutable.value.title,mutable.value.detail)}
  session?.check(ticket);val candidates=finder(c,pair);session?.check(ticket)
  val current=Bridge.config(c)
  if(current.identity!=pair.identity)throw BridgeFailure("PAIR_CHANGED","配对已变化，请重新连接。")
  if(current!=pair)return current to connect(current)
  // If the old PC was rebooting, it can come back at the same address
  // during the discovery window. Do not sleep through another backoff.
  if(candidates.isEmpty()&&refused)return pair to connect(pair)
  for(candidate in candidates){
   if(candidate.identity!=pair.identity)continue
   try{
   Transport.open(candidate,{val raw=Bridge.networkSocket(c,candidate.host);session?.track(raw,ticket)?:raw}).use{tls->Transport.write(tls,Transport.request(candidate,"ping"));val ack=Transport.read(tls);Transport.requireOk(ack);if(ack.optString("reason")!="pong")throw BridgeFailure("DISCOVERY_PROTOCOL","电脑版本不支持连接确认。")}
   session?.check(ticket);if(!Bridge.updateEndpoint(c,pair,candidate))throw BridgeFailure("PAIR_CHANGED","配对已变化，请重新连接。")
   if(candidate!=pair)Diagnostics.record(c,"PC_REDISCOVERED")
   return candidate to connect(candidate)
  }catch(e:kotlinx.coroutines.CancellationException){throw e}catch(_:Exception){}}
  session?.check(ticket);throw BridgeFailure("PC_NOT_FOUND","暂未找到已配对电脑。保持电脑程序运行和两端同网，后台会继续尝试。")
 }
 internal fun discover(c:Context,pair:PairConfig,targets:Set<String>?=null,udpPort:Int=32642):List<PairConfig>{
  if(targets!=null||udpPort!=32642)return query(c,pair,targets,udpPort)
  return lookups.find(pair){query(c,pair,null,udpPort)}
 }
 private fun query(c:Context,pair:PairConfig,targets:Set<String>?,udpPort:Int):List<PairConfig>{
  val nonce=ByteArray(32).apply{SecureRandom().nextBytes(this)}.joinToString(""){"%02X".format(it)};val bytes=DiscoveryProof.query(pair.token,nonce).toByteArray(Charsets.US_ASCII)
  val found=linkedMapOf<String,PairConfig>()
  LanDiscovery.exchange(c,bytes,setOf(udpPort),targets,2200,256){host,payload->
   val port=DiscoveryProof.verify(pair.token,nonce,payload)?:return@exchange false
   found[host]=pair.copy(host=host,port=port)
   // A valid response proves knowledge of this saved pairing. The subsequent
   // TLS pin and authenticated ping are still required before committing it.
   true
  }
  return found.values.toList()
 }
}
