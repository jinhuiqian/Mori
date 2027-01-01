package dev.mori

/** Capture readiness is independent of the authenticated transport lifetime.
 * Callers hold this monitor through queue publication to order the privacy fence
 * against output from a codec which is stopping on its own worker thread. */
internal class MirrorScreenPolicy {
 data class State(val epoch:Long,val suspended:Boolean,val needsConsent:Boolean)
 private var epoch=0L
 private var available=true
 private var projection=false
 @Synchronized fun state()=State(epoch,!available||!projection,!projection)
 @Synchronized fun deviceAvailable(value:Boolean):Boolean {
  if(available==value)return false
  available=value;epoch++;return true
 }
 @Synchronized fun grant(){projection=true;epoch++}
 @Synchronized fun revoke(){projection=false;epoch++}
 @Synchronized fun accepts(value:Long)=available&&projection&&epoch==value
}
