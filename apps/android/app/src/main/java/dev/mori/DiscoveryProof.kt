package dev.mori
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import java.security.MessageDigest
object DiscoveryProof {
 private val hex=Regex("[0-9A-F]{64}")
 fun sign(token:String,message:String):String {val key=token.chunked(2).map{it.toInt(16).toByte()}.toByteArray();return Mac.getInstance("HmacSHA256").apply{init(SecretKeySpec(key,"HmacSHA256"))}.doFinal(message.toByteArray(Charsets.US_ASCII)).joinToString(""){"%02X".format(it)}}
 fun query(token:String,nonce:String):String {require(hex.matches(nonce));val body="IBD1|Q|$nonce";return "$body|${sign(token,body)}"}
 fun verify(token:String,nonce:String,response:String):Int? {if(response.length>190)return null;val p=response.split('|');if(p.size!=5||p[0]!="IBD1"||p[1]!="A"||p[2]!=nonce||!hex.matches(p[4]))return null;val port=p[3].toIntOrNull()?:return null;if(port !in 1024..65535)return null;val expected=sign(token,p.take(4).joinToString("|"));return if(MessageDigest.isEqual(expected.toByteArray(Charsets.US_ASCII),p[4].toByteArray(Charsets.US_ASCII)))port else null}
 fun privateAddress(host:String):Boolean {val p=host.split('.').map{it.toIntOrNull()?:return false};return p.size==4&&p.all{it in 0..255}&&(p[0]==10||p[0]==192&&p[1]==168||p[0]==172&&p[1] in 16..31)}
}
