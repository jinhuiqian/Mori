package dev.mori
import java.net.InetSocketAddress
import java.net.Socket
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.X509Certificate
import java.util.UUID
import javax.net.ssl.*
import org.json.JSONObject
object Transport {
 fun open(config:PairConfig,socket:()->Socket={Socket()},timeout:Int=2500,stage:(String)->Unit={}):SSLSocket {
  stage("连接电脑");val raw=socket()
  try{
   raw.connect(InetSocketAddress(config.host,config.port),2000);raw.soTimeout=timeout;stage("校验设备证书")
   val trust=object:X509TrustManager{
    override fun getAcceptedIssuers()=emptyArray<X509Certificate>()
    override fun checkClientTrusted(chain:Array<X509Certificate>,auth:String){throw java.security.cert.CertificateException()}
    override fun checkServerTrusted(chain:Array<X509Certificate>,auth:String){val leaf=chain.firstOrNull()?:throw java.security.cert.CertificateException();leaf.checkValidity();val expected=config.pin.chunked(2).map{it.toInt(16).toByte()}.toByteArray();if(!MessageDigest.isEqual(MessageDigest.getInstance("SHA-256").digest(leaf.encoded),expected))throw java.security.cert.CertificateException("pin_mismatch")}
   }
   val context=SSLContext.getInstance("TLS").apply{init(null,arrayOf(trust),SecureRandom())}
   val tls=context.socketFactory.createSocket(raw,config.host,config.port,true) as SSLSocket
   try{tls.soTimeout=minOf(timeout,2500);tls.startHandshake();tls.soTimeout=timeout;stage("确认配对凭据");return tls}catch(e:Exception){tls.close();throw e}
  }catch(e:Exception){raw.close();throw e}
 }
 fun request(config:PairConfig,kind:String)=JSONObject().put("version",1).put("deviceName",NearbyProtocol.clean("${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}")).put("token",config.token).put("id",UUID.randomUUID().toString()).put("sentAt",System.currentTimeMillis()).put("source","").put("code","").put("test",false).put("kind",kind)
 fun write(tls:SSLSocket,message:JSONObject){tls.outputStream.write((message.toString()+"\n").toByteArray(Charsets.UTF_8));tls.outputStream.flush()}
 fun read(tls:SSLSocket):JSONObject {val bytes=java.io.ByteArrayOutputStream();while(bytes.size()<8192){val ch=tls.inputStream.read();if(ch<0)throw BridgeFailure("PC_CLOSED","电脑已断开，请确认程序正在运行。");if(ch==10)return try{JSONObject(bytes.toString("UTF-8"))}catch(e:Exception){throw BridgeFailure("PROTOCOL","电脑响应异常，请更新电脑程序。")};bytes.write(ch)};throw BridgeFailure("PROTOCOL","电脑响应过长。")}
 fun requireOk(ack:JSONObject){if(!ack.optBoolean("ok"))throw when(ack.optString("reason")){
  "device_inactive"->BridgeFailure("DEVICE_INACTIVE","电脑当前未选中本机")
 "device_busy"->BridgeFailure("DEVICE_BUSY","电脑正在处理其他操作，请稍后再试。")
  "unauthorized"->BridgeFailure("AUTH_REJECTED","配对凭据不匹配，请在连接设备中重新配对。")
  "stale"->BridgeFailure("CLOCK_SKEW","请开启手机和电脑的自动设置时间。")
  "update_changed"->BridgeFailure("UPDATE_CHANGED","电脑更新包已变化，请重新检查更新。")
  "invalid_message","invalid_content"->BridgeFailure("VERSION_MISMATCH","电脑程序版本较旧，请更新电脑程序。")
  else->BridgeFailure("PC_REJECTED","电脑暂时无法处理请求，请稍后重试。")
 }}
 fun send(config:PairConfig,code:String,source:String,test:Boolean,ping:Boolean=false,socket:()->Socket={Socket()},stage:(String)->Unit={}):String{
  open(config,socket,stage=stage).use{tls->write(tls,request(config,if(ping)"ping" else "otp").put("code",code).put("source",source.take(40)).put("test",test));val ack=read(tls);requireOk(ack);val reason=ack.optString("reason");if(ping&&reason!="pong")throw BridgeFailure("UPDATE_PC","请先更新电脑程序。");return reason}
 }
}
