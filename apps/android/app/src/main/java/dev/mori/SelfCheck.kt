package dev.mori
import android.content.Context
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
object SelfCheck {
 private val mutable=MutableStateFlow(CheckResult());val state=mutable.asStateFlow()
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO);private var job:Job?=null;private var generation=0L
 @Synchronized internal fun currentRun()=generation
 @Synchronized internal fun stopRun(ticket:Long){
    if(ticket==generation&&(mutable.value.running||mutable.value.awaiting))cancel()
 }
 @Synchronized internal fun confirmRun(ticket:Long,seen:Boolean){
    if(ticket==generation&&mutable.value.awaiting)confirm(seen)
 }
 internal var backendFactory:(Context,()->Boolean)->CheckBackend<PairConfig> = {c,valid->NativeCheckBackend(c,valid)}
 @Synchronized fun start(c:Context,allowed:()->Boolean={true}):Long {
    if(mutable.value.running||!allowed())return 0L
    val ticket=++generation
    mutable.value=CheckResult(running=true)
    job=scope.launch{
        val active={synchronized(this@SelfCheck){ticket==generation}&&isActive&&allowed()}
        try{
            SelfCheckEngine.run(backendFactory(c.applicationContext,active),active){result->
                synchronized(this@SelfCheck){if(ticket==generation&&allowed())mutable.value=result}
            }
        }catch(_:CancellationException){
            synchronized(this@SelfCheck){if(ticket==generation)cancel()}
        }
    }
    return ticket
 }
 @Synchronized fun cancel(){generation++;job?.cancel();job=null;if(mutable.value.running||mutable.value.awaiting)mutable.value=mutable.value.copy(running=false,cancelled=true,rows=mutable.value.rows.map{if(it.mark==CheckMark.RUNNING||it.mark==CheckMark.WAITING)it.copy(mark=CheckMark.PENDING,detail="已取消，未完成检查。")else it})}
 @Synchronized fun confirm(seen:Boolean){mutable.value=mutable.value.confirm(seen)}
 fun report(c:Context)="版本 ${UpdateManager.version(c)}\n"+mutable.value.report()+"\n\n接收与后台状态\n"+Diagnostics.report(c)+"\n短信权限 "+(c.checkSelfPermission(android.Manifest.permission.RECEIVE_SMS)==android.content.pm.PackageManager.PERMISSION_GRANTED)+"\n通知权限 "+c.getSystemService(android.app.NotificationManager::class.java).areNotificationsEnabled()+"\n（不包含验证码、短信、地址或配对凭据）"
}
internal class NativeCheckBackend(private val c:Context,private val active:()->Boolean,private val targets:Set<String>?=null,private val discoveryPort:Int=32642):CheckBackend<PairConfig>{
 private var saved:PairConfig?=null
 private fun guard(){if(!active())throw CancellationException();val original=saved?:return;val now=try{Bridge.config(c)}catch(_:Exception){throw CheckIssue("配对已被清除，请先重新配对。",CheckAction.PAIR)};if(now.pin!=original.pin||now.token!=original.token)throw CheckIssue("配对已经变化，自检已停止，请重新开始。",CheckAction.RETRY)}
 override fun discover():List<PairConfig>{
  saved=try{Bridge.config(c)}catch(_:Exception){throw CheckIssue("请先在连接设备中选择电脑配对。",CheckAction.PAIR)}
  if(!PeerNetworkMonitor.available(c))throw CheckIssue("请让两端连接同一 Wi-Fi，或让电脑连接手机热点。",CheckAction.WIFI)
  guard();val peers=try{PeerConnector.discover(c,saved!!,targets,discoveryPort)}catch(_:Exception){throw CheckIssue("局域网发现未完成，请检查 Wi-Fi 和本应用联网权限。",CheckAction.WIFI)};guard()
  if(peers.isEmpty()){
   val reachable=try{guard();Transport.send(saved!!,"","",false,ping=true,socket={Bridge.networkSocket(c,saved!!.host)})=="pong"}catch(_:CancellationException){throw CancellationException()}catch(_:Exception){false};guard()
   throw CheckIssue(if(reachable)"固定地址可以连接，但广播发现没有响应。当前同步仍可能正常，自动找回电脑尚未通过。请检查电脑的本地网络授权，以及路由器的访客网络或设备隔离。" else "没有找到已配对电脑。请保持电脑上的 Mori 运行、两端连接同一局域网，并检查系统防火墙是否允许 Mori 的局域网通信。",CheckAction.DESKTOP)
  };return peers
 }
 override fun authenticate(peer:PairConfig){guard();try{Transport.open(peer,{Bridge.networkSocket(c,peer.host)}).use{tls->guard();Transport.write(tls,Transport.request(peer,"ping"));val ack=Transport.read(tls);Transport.requireOk(ack);if(ack.optString("reason")!="pong")throw CheckIssue("电脑版本未正确响应，请先更新电脑程序。",CheckAction.DESKTOP)};guard()}catch(e:CancellationException){throw e}catch(e:CheckIssue){throw e}catch(e:javax.net.ssl.SSLException){throw CheckIssue("电脑证书与原配对不一致。未发送测试消息，请确认是原来的电脑；更换电脑时需重新配对。",CheckAction.PAIR)}catch(e:BridgeFailure){throw CheckIssue(if(e.code=="AUTH_REJECTED")"电脑拒绝了原配对凭据，请确认原电脑或重新配对。" else "电脑身份确认未完成，请检查电脑程序后重试。",if(e.code=="AUTH_REJECTED")CheckAction.PAIR else CheckAction.DESKTOP)}catch(_:Exception){throw CheckIssue("已找到电脑，但身份校验连接中断，请检查电脑程序和本地网络。",CheckAction.DESKTOP)}}
 override fun send(peer:PairConfig){guard();Thread.sleep(1500);guard();try{Transport.open(peer,{Bridge.networkSocket(c,peer.host)}).use{tls->guard();val code=(100000+java.security.SecureRandom().nextInt(900000)).toString();val request=Transport.request(peer,"otp").put("source","连接自检").put("code",code).put("test",true).put("expiresAt",System.currentTimeMillis()+30000);Transport.write(tls,request);val ack=Transport.read(tls);Transport.requireOk(ack);if(ack.optString("reason")!="accepted")throw CheckIssue("电脑没有作为新消息接收此次测试，请再测一次。",CheckAction.RETRY)}}catch(e:CancellationException){throw e}catch(e:CheckIssue){throw e}catch(_:Exception){throw CheckIssue("没有收到电脑的接收确认。请确认电脑仍在线，再测一次。",CheckAction.RETRY)}}
}
