package dev.mori
import java.security.MessageDigest
import java.util.Base64

data class NearbyPeer(val host:String,val port:Int,val name:String)
object NearbyProtocol {
 fun hex(value:String)=value.matches(Regex("[0-9A-F]{64}"))
 internal fun phoneIdentity(androidId:String?,pin:String):String? {
  if(androidId==null||!androidId.matches(Regex("[0-9a-fA-F]{1,16}"))||androidId.all{it=='0'}||!hex(pin))return null
  val scoped="Mori phone identity v1|$pin|${androidId.lowercase().padStart(16,'0')}"
  return MessageDigest.getInstance("SHA-256").digest(scoped.toByteArray(Charsets.US_ASCII)).joinToString(""){"%02X".format(it)}
 }
 fun comparison(pin:String,client:String,server:String,id:String):String {
  require(listOf(pin,client,server,id).all{hex(it)})
  return MessageDigest.getInstance("SHA-256").digest("FNP1|$pin|$client|$server|$id".toByteArray(Charsets.US_ASCII)).joinToString(""){"%02X".format(it)}.take(16).chunked(4).joinToString(" ")
 }
 fun clean(value:String)=value.filter{!Character.isISOControl(it)&&Character.getType(it)!=Character.FORMAT.toInt()}.take(40).trim().ifEmpty{"附近电脑"}
 fun query(nonce:String):String{require(hex(nonce));return "FND1|Q|$nonce"}
 fun parse(host:String,nonce:String,reply:String):NearbyPeer?=try{
  val parts=reply.split('|');if(reply.length>512||parts.size!=5||parts[0]!="FND1"||parts[1]!="A"||parts[2]!=nonce||!DiscoveryProof.privateAddress(host))null else {
   val port=parts[3].toInt();if(port !in 1024..65535)null else NearbyPeer(host,port,clean(String(Base64.getDecoder().decode(parts[4]),Charsets.UTF_8)))
  }
 }catch(_:Exception){null}
}
