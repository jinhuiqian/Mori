package dev.mori

import java.nio.ByteBuffer
import java.security.SecureRandom
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

data class PendingOtp(val code:String,val source:String,val id:String,val sentAt:Long,val createdElapsed:Long,val identity:String){
 fun expired(now:Long)=!MoriBackground.valid(now,createdElapsed)
 override fun toString()="PendingOtp(REDACTED)"
}
class OtpOutbox {
 private val queue=java.util.ArrayDeque<PendingOtp>()
 private val recent=linkedMapOf<ByteBuffer,Long>()
 // The last delivery can be the last event for hours. Keep a keyed duplicate
 // marker, not the code or source label, after the queued message is retired.
 private val marker by lazy {
  Mac.getInstance("HmacSHA256").apply {
   init(SecretKeySpec(ByteArray(32).also(SecureRandom()::nextBytes), "HmacSHA256"))
  }
 }
 private fun duplicateKey(item:PendingOtp):ByteBuffer {
  marker.update(item.identity.toByteArray())
  marker.update(0.toByte())
  marker.update(item.source.toByteArray())
  marker.update(0.toByte())
  return ByteBuffer.wrap(marker.doFinal(item.code.toByteArray())).asReadOnlyBuffer()
 }
 @Synchronized fun add(item:PendingOtp,now:Long):Boolean {
  queue.removeAll{it.expired(now)}
  if(!MoriBackground.admit(now,item.createdElapsed,queue.size))return false
  while(recent.isNotEmpty()&&!MoriBackground.recent(now,recent.values.first()))recent.remove(recent.keys.first())
  val key=duplicateKey(item)
  if(recent.containsKey(key))return false
  while(recent.size>=128)recent.remove(recent.keys.first())
  recent[key]=now
  queue.addLast(item)
  return true
 }
 @Synchronized fun first()=queue.peekFirst()
 @Synchronized fun contains(item:PendingOtp)=queue.contains(item)
 @Synchronized fun remove(item:PendingOtp){queue.remove(item)}
 @Synchronized fun clear(){queue.clear();recent.clear()}
}
