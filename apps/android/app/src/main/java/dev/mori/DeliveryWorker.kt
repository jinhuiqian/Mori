package dev.mori

import kotlinx.coroutines.*

/** The queue stays in memory. A replaced worker cannot take a new job or
 * publish the result of a blocking call that finished after clear(). */
internal class DeliveryWorker(
    private val scope:CoroutineScope,
    private val now:()->Long,
    private val enabled:()->Boolean,
    private val samePeer:(PendingOtp)->Boolean,
    private val attempt:(PendingOtp,()->Boolean)->Boolean,
    private val record:(String)->Unit,
    private val waitRetry:suspend (Long)->Unit={delay(it)}
){
    private val outbox=OtpOutbox()
    private var worker:Job?=null

    @Synchronized fun clear(){
        outbox.clear()
        worker?.cancel()
        worker=null
    }

    @Synchronized fun add(item:PendingOtp):Boolean{
        if(!enabled()||!samePeer(item)||!outbox.add(item,now()))return false
        if(worker?.isActive==true)return true
        val task=scope.launch(start=CoroutineStart.LAZY){drain(currentCoroutineContext().job)}
        worker=task
        task.start()
        return true
    }

    @Synchronized private fun take(owner:Job):PendingOtp?{
        if(worker!==owner||!owner.isActive)return null
        return outbox.first().also{if(it==null)worker=null}
    }

    private suspend fun drain(owner:Job){
        while(owner.isActive){
            val item=take(owner)?:return
            fun eligible():Boolean=owner.isActive && outbox.contains(item) &&
                !item.expired(now()) && enabled() && samePeer(item)
            if(item.expired(now())){
                outbox.remove(item)
                record("OTP_EXPIRED")
                continue
            }
            val sent=try{eligible()&&attempt(item,::eligible)}catch(_:Exception){
                owner.ensureActive()
                false
            }
            owner.ensureActive()
            if(sent){
                outbox.remove(item)
                continue
            }
            val wait=MoriBackground.retry(now(),item.createdElapsed,enabled(),samePeer(item),outbox.contains(item))
            if(wait==0L){
                outbox.remove(item)
                if(item.expired(now()))record("OTP_EXPIRED")
            }else{
                record("OTP_WAITING_RETRY")
                waitRetry(wait)
            }
        }
    }
}
