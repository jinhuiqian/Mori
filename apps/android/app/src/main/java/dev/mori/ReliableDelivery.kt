package dev.mori
import android.content.Context
import android.os.SystemClock
import android.os.PowerManager
import kotlinx.coroutines.*
object ReliableDelivery {
 internal var sendAttempt:(Context,PendingOtp,()->Boolean)->Boolean=Bridge::sendPending
 private val scope=CoroutineScope(SupervisorJob()+Dispatchers.IO)
 private var delivery:DeliveryWorker?=null
 fun identity(pair:PairConfig)=pair.identity
 private fun enabled(c:Context)=RecoveryPolicy.canDeliverOtp(ForegroundConnection.active,BackgroundSyncService.wanted(c))
 private fun worker(c:Context)=DeliveryWorker(scope,SystemClock::elapsedRealtime,
  enabled={enabled(c)},
  samePeer={item->runCatching{transferPeer(c)==item.identity}.getOrDefault(false)},
  attempt={item,valid->
   val wake=c.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK,"Mori:retry")
   try{
    try{wake.acquire(10000)}catch(_:SecurityException){}
    sendAttempt(c,item,valid)
   }finally{if(wake.isHeld)runCatching{wake.release()}}
  },
  record={Diagnostics.record(c,it)}
 )
 @Synchronized fun clear(){delivery?.clear();delivery=null}
 fun enqueue(c:Context,code:String,source:String,
             epoch:Long=Bridge.presentationGeneration.get(),
             created:Long=SystemClock.elapsedRealtime(),timestamp:Long=System.currentTimeMillis()){
  synchronized(Bridge){
   if(epoch!=Bridge.presentationGeneration.get()||!MoriBackground.valid(SystemClock.elapsedRealtime(),created))return
   if(!enabled(c)){Diagnostics.record(c,"SYNC_DISABLED");return}
   val peer=runCatching{transferPeer(c)}.getOrNull()?:return
   val item=PendingOtp(code,source,java.util.UUID.randomUUID().toString(),timestamp,created,peer)
   synchronized(this){
    val current=delivery?:worker(c.applicationContext).also{delivery=it}
    current.add(item)
   }
  }
 }
}
