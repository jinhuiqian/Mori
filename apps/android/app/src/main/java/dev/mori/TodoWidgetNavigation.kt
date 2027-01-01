package dev.mori

/** A validated widget body route waits for presentation readiness without consuming its sequence. */
internal object TodoWidgetNavigation {
 data class Scope(val peer:String,val day:String,val generation:Long)
 enum class Readiness { WAIT, READY, STALE }
 fun sameRequest(sequence:Long,routeSequence:Long?,currentSequence:Long,currentRouteSequence:Long?)=
  MoriWorkspace.sameRequest(sequence,routeSequence?:-1,currentSequence,currentRouteSequence?:-1)
 fun readiness(expected:Scope,currentPeer:String,today:String,generation:Long,restored:Boolean,foreground:Boolean,locked:Boolean,selected:String,devices:Set<String>):Readiness {
  var flags=0
  if(expected.peer.isNotEmpty()&&expected.peer==currentPeer) flags=flags or 1
  if(expected.day==today) flags=flags or 2
  if(restored) flags=flags or 4
  if(foreground) flags=flags or 8
  if(!locked) flags=flags or 16
  if(selected==expected.peer) flags=flags or 32
  if(expected.peer in devices) flags=flags or 64
  return Readiness.entries[MoriWorkspace.routeState(flags, expected.generation, generation)]
 }
}
