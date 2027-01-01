package dev.mori

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import java.net.Socket
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.net.ssl.SSLException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

data class ConnectionState(val title:String="尚未配对",val detail:String="在连接设备中选择电脑后，会自动检查连接。",val error:String="",val busy:Boolean=false,val verified:Boolean=false)
object Bridge {
 internal val presentationGeneration=java.util.concurrent.atomic.AtomicLong(1)
 internal val workspaceEpoch=MutableStateFlow(1L)
 private fun nextWorkspace(){
  workspaceEpoch.value=presentationGeneration.incrementAndGet()
  Todos.release()
  ClipboardHistory.release()
  FileThumbnails.clear()
 }
 private val pairCache=PairConfigCache()
 internal val pairingDecryptions:Long get()=pairCache.decryptions
 private val mutable=MutableStateFlow(ConnectionState());val state=mutable.asStateFlow()
 private val pairMutable=MutableStateFlow(false);val pairing=pairMutable.asStateFlow()
 @Volatile var status="尚未收到验证码";private val recent=mutableMapOf<String,Long>()
 private val history=java.util.ArrayDeque<String>()
 private fun key():SecretKey {val ks=KeyStore.getInstance("AndroidKeyStore").apply{load(null)};(ks.getKey("mori",null) as? SecretKey)?.let{return it};return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES,"AndroidKeyStore").apply{init(KeyGenParameterSpec.Builder("mori",KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT).setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())}.generateKey()}
 internal fun seal(text:String)=String(sealBytes(text),Charsets.US_ASCII)
 internal fun sealBytes(text:String):ByteArray{
  val cipher=Cipher.getInstance("AES/GCM/NoPadding")
  cipher.init(Cipher.ENCRYPT_MODE,key())
  return Base64.encode(cipher.iv+cipher.doFinal(text.toByteArray(Charsets.UTF_8)),Base64.NO_WRAP)
 }
 internal fun unseal(text:String)=unsealBytes(text.toByteArray(Charsets.US_ASCII))
 internal fun unsealBytes(encoded:ByteArray):String{
  val bytes=Base64.decode(encoded,Base64.NO_WRAP)
  require(bytes.size>=29)
  val cipher=Cipher.getInstance("AES/GCM/NoPadding")
  cipher.init(Cipher.DECRYPT_MODE,key(),GCMParameterSpec(128,bytes.copyOfRange(0,12)))
  return String(cipher.doFinal(bytes.copyOfRange(12,bytes.size)),Charsets.UTF_8)
 }
 fun connectionWaiting(){mutable.value=ConnectionState("等待电脑上线","保持两端同网，后台自动重连")}
 fun connectionReady(){mutable.value=ConnectionState("已连接电脑","局域网同步已就绪",verified=true)}
 fun connectionInactive(){mutable.value=ConnectionState("未选中此手机","在电脑的设备菜单切换后继续同步")}
 fun offline(){mutable.value=ConnectionState("局域网已断开","恢复 Wi-Fi 或手机热点连接后会自动重连")}
 @Synchronized fun commitDeviceSelection(c:Context,id:String,uri:String,name:String,remote:Boolean,allowed:()->Boolean){
  val mode=if(remote)MoriComputers.REMOTE else MoriComputers.LOCAL
  activate(c,RememberedComputer(id,name,uri),mode,allowed)
 }
 @Synchronized fun save(c:Context,input:String,displayName:String=""){
  val pair=PairConfig.parse(input)
  val canonical="mori://pair?host=${pair.host}&port=${pair.port}&pin=${pair.pin}&token=${pair.token}"
  activate(c,RememberedComputer(transferPeer(pair),displayName,canonical),MoriComputers.PAIR){true}
 }
 private fun activate(c:Context,target:RememberedComputer,mode:Int,allowed:()->Boolean){
  if(!allowed())throw kotlinx.coroutines.CancellationException()
  val prior=if(paired(c))config(c)else null
  try{
   val switched=RememberedComputers.activate(c,prior,target,mode,allowed){
    PhoneLibrary.bindLegacyFolders(c)
    nextWorkspace()
    CompanionLink.stop()
    c.stopService(android.content.Intent(c,MirrorService::class.java))
    OutgoingJobs.pauseOtherPeers(c,target.id)
    FileReceiveManager.resetPairView()
    c.stopService(android.content.Intent(c,FileTransferService::class.java))
    SelfCheck.cancel()
    ReliableDelivery.clear()
    CodexMessages.clear(c)
    PeerConnector.reset()
   }
   if(!switched)return
   pairMutable.value=true
   TodoReminders.changed(c)
   // The pair is committed. A slow or offline computer must not lock
   // the selector or overwrite the first ready event with a busy state.
   mutable.value=ConnectionState("正在连接电脑","上线后自动恢复连接")
   DevicePresence.refresh(c)
   UpdateManager.restartWatch(c)
   if(ForegroundConnection.active||BackgroundSyncService.running.value)CompanionLink.start(c)
  }catch(e:kotlinx.coroutines.CancellationException){throw e}
   catch(e:BridgeFailure){throw e}
   catch(_:Exception){throw BridgeFailure("PAIR_SAVE","无法保存配对信息，暂时不要卸载应用。")}
 }
 fun paired(c:Context)=c.getSharedPreferences("bridge",0).contains("pair")
 fun config(c:Context):PairConfig {
  val stored=c.getSharedPreferences("bridge",0).getString("pair",null)?:throw BridgeFailure("NOT_PAIRED", "尚未保存配对，请先在连接设备中选择电脑。")
  try {return pairCache.read(stored){record->val bytes=Base64.decode(record,Base64.NO_WRAP);if(bytes.size<29)throw Exception();val cipher=Cipher.getInstance("AES/GCM/NoPadding");cipher.init(Cipher.DECRYPT_MODE,key(),GCMParameterSpec(128,bytes.copyOfRange(0,12)));PairConfig.parse(String(cipher.doFinal(bytes.copyOfRange(12,bytes.size)),Charsets.UTF_8))}}
  catch(e:BridgeFailure){throw e}catch(e:Exception){throw BridgeFailure("PAIR_READ", "已保存的配对信息无法解密，请重新配对覆盖配对，无需卸载。")}
 }
 fun peerState(title:String,detail:String,verified:Boolean=false){if(!mutable.value.busy)mutable.value=ConnectionState(title,detail,verified=verified)}
 @Synchronized fun restore(c:Context){if(paired(c))RememberedComputers.remember(c,config(c));else RememberedComputers.load(c);PhoneLibrary.bindLegacyFolders(c);pairMutable.value=paired(c);if(mutable.value.busy)return;if(paired(c)&&PeerConnector.state.value.title.isNotEmpty())return;try {val pair=config(c);mutable.value=ConnectionState("已保存电脑",pair.host+" · 点击诊断检查当前连接")}catch(e:BridgeFailure){if(e.code!="NOT_PAIRED")failure(e)else mutable.value=ConnectionState()}}
 @Synchronized fun forget(c:Context){nextWorkspace();CompanionLink.stop();c.stopService(android.content.Intent(c,MirrorService::class.java));DevicePresence.stop();RememberedComputers.forgetAll(c);ComputerAccess.forgetAll(c);OutgoingJobs.pairChanged(c,"");FileReceiveManager.resetPairView();c.stopService(android.content.Intent(c,FileTransferService::class.java));SelfCheck.cancel();ReliableDelivery.clear();CodexMessages.clear(c);PeerConnector.reset();UpdateManager.stopWatch();pairCache.clear();pairMutable.value=false;TodoReminders.changed(c);mutable.value=ConnectionState()}
 fun failure(e:Exception){val stage=mutable.value.title;val f=when(e){
  is BridgeFailure->e
  is java.net.ConnectException->BridgeFailure("CONNECT_REFUSED","电脑未接受连接。请确认电脑端 Mori正在运行，且两端在同一局域网。")
  is java.net.SocketTimeoutException->BridgeFailure("TIMEOUT","在“$stage”阶段超时。检查同一网络、电脑防火墙和访客 Wi-Fi 隔离，然后重试。")
  is java.net.NoRouteToHostException->BridgeFailure("NO_ROUTE","无法到达电脑。确认两端同网，再打开连接设备重试。")
  is SSLException,is java.security.cert.CertificateException->BridgeFailure("TLS_CERT","设备证书校验失败。确认两端时间正确，再通过连接设备重新配对。")
  is SecurityException->BridgeFailure("NETWORK_PERMISSION","系统阻止了网络或密钥访问，请在应用设置检查联网权限。")
  is java.io.IOException->BridgeFailure("CONNECTION_IO","连接中断。保持电脑程序运行，再点击重新诊断。")
  else->BridgeFailure("INTERNAL_${e.javaClass.simpleName}","应用处理失败，请复制诊断信息；无需反复卸载安装。")
 };mutable.value=ConnectionState("未连接",f.message,f.code);status=f.message}
 fun networkSocket(c:Context,host:String):Socket = PeerNetworkMonitor.socket(c,host)
 fun send(c:Context,code:String="",source:String="",test:Boolean=false,ping:Boolean=false):Boolean {
  mutable.value=ConnectionState("正在连接电脑","正在验证已有配对…",busy=true)
  return try {val (pair,tls)=PeerConnector.open(c);tls.use{if(config(c).pin!=pair.pin||config(c).token!=pair.token)throw BridgeFailure("PAIR_CHANGED","配对已改变。");Transport.write(it,Transport.request(pair,if(ping)"ping" else "otp").put("code",code).put("source",source.take(40)).put("test",test));val ack=Transport.read(it);Transport.requireOk(ack);if(ping&&ack.optString("reason")!="pong")throw BridgeFailure("UPDATE_PC","请更新电脑程序。")};if(!ping&&!test)Diagnostics.record(c,"OTP_SENT");mutable.value=ConnectionState(if(ping)"已连接电脑" else "电脑已确认收到",if(ping)pair.host+" · 可以发送模拟验证码" else if(test)"查看电脑顶部灵动岛，点击数字复制。" else "验证码已送达。",verified=true);if(!ping)status=if(test)"模拟测试已送达" else "真实验证码已送达";true}catch(e:Exception){failure(e);if(!ping&&!test)Diagnostics.record(c,"SEND_FAILED:"+mutable.value.error);false}
 }
 @Synchronized fun updateEndpoint(c:Context,expected:PairConfig,replacement:PairConfig):Boolean {
  val current=config(c)
  if(current==replacement)return true
  if(current!=expected||transferPeer(current)!=transferPeer(replacement))return false
  PairConfig.parse("mori://pair?host=${replacement.host}&port=${replacement.port}&pin=${current.pin}&token=${current.token}")
  return RememberedComputers.refreshAddress(c,replacement)
 }
 fun sendPending(c:Context,item:PendingOtp,allowed:()->Boolean):Boolean {
  fun current()=allowed()&&runCatching{transferPeer(c)==item.identity}.getOrDefault(false)
  if(!current())return false
  return try{
   ReconnectSession().use{session->
    val(pair,tls)=PeerConnector.open(c,session=session)
    tls.use{
     if(!current()||ReliableDelivery.identity(pair)!=item.identity)return false
     Transport.write(it,Transport.request(pair,"otp").put("id",item.id).put("sentAt",item.sentAt)
      .put("expiresAt",item.sentAt+60000).put("code",item.code).put("source",item.source.take(40)))
     Transport.requireOk(Transport.read(it))
    }
   }
   synchronized(this){
    if(!current())return false
    Diagnostics.record(c,"OTP_SENT")
    status="真实验证码已送达"
    mutable.value=ConnectionState("电脑已确认收到","验证码已送达。",verified=true)
   }
   true
  }catch(e:Exception){
   synchronized(this){
    if(current()){failure(e);Diagnostics.record(c,"SEND_FAILED:"+mutable.value.error)}
   }
   false
  }
 }
 fun report(c:Context):String = SelfCheck.report(c)
}
