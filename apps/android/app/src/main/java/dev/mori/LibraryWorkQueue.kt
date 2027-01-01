package dev.mori
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

internal class LibraryCancellation {
 private val gate=Any();private val callbacks=mutableListOf<()->Unit>();@Volatile var cancelled=false;private set
 fun onCancel(action:()->Unit){val run=synchronized(gate){if(cancelled)true else{callbacks.add(action);false}};if(run)action()}
 fun cancel(){val pending=synchronized(gate){if(cancelled)return;cancelled=true;callbacks.toList().also{callbacks.clear()}};pending.forEach{runCatching{it()}}}
}
/** The queue is owned by one connection. Cancelled thumbnails must release
 * their slot immediately, even when both decoders are blocked in a provider. */
internal class LibraryWorkQueue(
    scope:CoroutineScope,
    private val handle:(JSONObject,LibraryCancellation)->JSONObject,
    private val deliver:(JSONObject)->Unit
):AutoCloseable {
    private class Work(val id:String,val request:JSONObject) {
        val cancel=LibraryCancellation()
        val thumbnail=request.optString("op")=="thumbnail"
    }
    private val closed=AtomicBoolean()
    private val valid=Regex("[a-f0-9]{32}")
    private val gate=Any()
    private val waiting=linkedMapOf<String,Work>()
    private val running=mutableMapOf<String,Work>()
    private val wake=Channel<Unit>(2)
    private val workers=List(2){
        scope.launch(Dispatchers.IO){
            for(ignored in wake){
                while(isActive){
                    val work=take()?:break
                    try{
                        if(closed.get()||work.cancel.cancelled)continue
                        val response=try{
                            handle(work.request,work.cancel)
                        }catch(_:Exception){
                            // Request-local cancellation cannot retire a shared worker.
                            ensureActive()
                            JSONObject().put("kind","library_result").put("id",work.id)
                                .put("ok",false).put("reason","unavailable")
                        }
                        if(isActive&&!closed.get()&&!work.cancel.cancelled)deliver(response)
                    }finally{
                        synchronized(gate){running.remove(work.id)}
                    }
                }
            }
        }
    }

    private fun take():Work?=synchronized(gate){
        if(closed.get())return@synchronized null
        // A tapped photo, folder or save request wins over speculative tiles.
        val next=waiting.values.firstOrNull{!it.thumbnail}?:waiting.values.firstOrNull()
            ?:return@synchronized null
        waiting.remove(next.id)
        running[next.id]=next
        next
    }
    fun submit(request:JSONObject):Boolean{
        val id=request.optString("id")
        if(!valid.matches(id))return false
        synchronized(gate){
            if(closed.get()||waiting.size>=8||id in waiting||id in running)return false
            waiting[id]=Work(id,request)
        }
        // At capacity both workers already have a wakeup and will drain pending tasks.
        wake.trySend(Unit)
        return true
    }
    fun cancel(id:String){
        val work=synchronized(gate){waiting.remove(id)?:running[id]}
        work?.cancel?.cancel()
    }
    fun cancelAll(){
        val snapshot=synchronized(gate){
            (waiting.values+running.values).also{waiting.clear()}
        }
        snapshot.forEach{it.cancel.cancel()}
    }
    override fun close(){
        if(!closed.compareAndSet(false,true))return
        cancelAll()
        wake.cancel()
        workers.forEach{it.cancel()}
    }
}
