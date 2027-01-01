package dev.mori

import android.content.Context

/** Activity and service leases share exactly one connection per channel. */
internal object ForegroundConnection {
 private val owners=java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
 val active get()=owners.isNotEmpty()
 fun acquire(c:Context,owner:String){owners.add(owner);refresh(c)}
 fun refresh(c:Context){
  if(active)LinkService.refresh(c.applicationContext,false,false)
 }
 fun release(owner:String){
  owners.remove(owner)
  releaseIfIdle()
 }
 fun releaseIfIdle(){
  val owners=(if(active)1 else 0) or (if(BackgroundSyncService.running.value)2 else 0)
  if(MoriLink.service(1,owners,0,0) and 64!=0){
   UpdateManager.stopWatch()
   DevicePresence.stop()
   PeerNetworkMonitor.stop()
   CompanionLink.stop()
  }
 }
}
