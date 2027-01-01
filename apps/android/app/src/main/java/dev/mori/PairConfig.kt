package dev.mori

import java.net.URI
import java.net.URLDecoder

class BridgeFailure(val code: String, override val message: String): Exception(message)
data class PairConfig(val host: String, val port: Int, val pin: String, val token: String) {
 internal val identity:String by lazy {java.security.MessageDigest.getInstance("SHA-256").digest((pin+"|"+token).toByteArray()).joinToString(""){b->"%02X".format(b)}}
 companion object {
  fun parse(input: String): PairConfig {
   if(input.length>2048) throw BridgeFailure("PAIR_TOO_LONG", "配对数据内容过长，请重新连接电脑。")
   val uri=try{URI(input.trim())}catch(e:Exception){throw BridgeFailure("PAIR_INVALID", "不是有效配对信息，请重新连接电脑。")}
   if(uri.scheme!="mori" || uri.host!="pair")throw BridgeFailure("PAIR_WRONG_APP", "这不是 Mori 配对信息，请在连接设备中重新配对。")
   val values=mutableMapOf<String,String>()
   try { for(part in (uri.rawQuery?:"").split('&')) {val kv=part.split('=',limit=2);if(kv.size!=2)throw Exception();val name=URLDecoder.decode(kv[0],"UTF-8");if(values.containsKey(name))throw Exception();values[name]=URLDecoder.decode(kv[1],"UTF-8")} }
   catch(e:Exception){throw BridgeFailure("PAIR_INVALID", "配对信息参数损坏，请重新配对。")}
   val host=values["host"]?:"";val octets=host.split('.')
   val valid=octets.size==4&&octets.all{it.matches(Regex("[0-9]{1,3}"))&&it.toInt() in 0..255}
   val ip=if(valid)octets.map{it.toInt()} else emptyList()
   if(!valid || !(ip[0]==10 || (ip[0]==192&&ip[1]==168)||(ip[0]==172&&ip[1] in 16..31)))
    throw BridgeFailure("PAIR_NOT_LAN", "电脑配对数据使用了非局域网地址 $host。请确认电脑使用实际的以太网或 Wi-Fi，并重新打开电脑的连接设备页面。")
   val port=values["port"]?.toIntOrNull();if(port==null||port !in 1024..65535)throw BridgeFailure("PAIR_PORT", "配对端口不匹配，请使用最新电脑程序重新配对。")
   val hex=Regex("[0-9a-fA-F]{64}")
   if(!hex.matches(values["pin"]?:""))throw BridgeFailure("PAIR_CERT", "配对数据缺少有效的设备证书，请重新生成配对信息。")
   if(!hex.matches(values["token"]?:""))throw BridgeFailure("PAIR_TOKEN", "配对数据缺少连接凭据，请重新生成配对信息。")
   return PairConfig(host,port,values["pin"]!!.uppercase(),values["token"]!!)
  }
 }
 override fun toString()="PairConfig(host=$host, credentials=REDACTED)"
}
