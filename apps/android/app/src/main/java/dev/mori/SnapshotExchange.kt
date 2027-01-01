package dev.mori

import org.json.JSONObject
import java.util.UUID

/**
 * One cursor per channel and connection. The shared Rust cursor owns ordering,
 * size and acknowledgement checks. Only a complete snapshot enters the store.
 */
internal abstract class SnapshotExchange<S:Any>(
    private val history:Boolean,
    protected val alive:()->Boolean
) {
    private val prefix=if(history)"history_" else "todo_"
    private val cursor=LongArray(6)
    private var outgoing:S?=null
    private var incoming:S?=null
    private var outgoingId=""
    private var incomingId=""
    private var sent=-1L
    private var offered=-1L
    private var acceptedId=""
    private var responseTo=""
    @Volatile var blocked=false
        private set
    // Called once per connection and channel, including a failed local
    // store that can't offer its first snapshot.
    var onPaused:(()->Unit)?=null
    private fun notifyPaused(){
        val notice=onPaused?:return
        onPaused=null
        if(alive())notice()
    }

    protected abstract val failed:Boolean
    protected abstract fun pending(since:Long):Pair<S,Long>?
    protected abstract fun header(state:S):JSONObject
    protected abstract fun open(header:JSONObject):S
    protected abstract fun count(state:S):Int
    protected abstract fun row(state:S,index:Int):JSONObject
    protected abstract fun append(state:S,item:JSONObject):Long
    protected abstract fun commit(state:S)
    protected open fun acknowledged(state:S) {}
    protected open val coordinated: Boolean get() = false
    // A non-null result is the revision now known to both sides. A local
    // edit during download requires another phone offer instead of a write.
    protected open fun commitReply(state:S, expected:Long):Long? = null

    private fun step(event:Int,index:Long=0,value:Long=0):Boolean {
        val effect=MoriSync.exchange(cursor,history,event,index,value)
        check(effect>=0){"sync_order"}
        return effect==1
    }

    private fun JSONObject.number(key:String):Long=when(val n=get(key)){
        is Int->n.toLong()
        is Long->n
        else->throw IllegalArgumentException(key)
    }
    private fun packet(kind:String,id:String)=JSONObject().put("kind",prefix+kind).put("id",id)
    private fun block(){
        blocked=true
        incoming=null
        outgoing=null
        incomingId=""
        outgoingId=""
        notifyPaused()
    }

    @Synchronized fun pump(send:(JSONObject)->Unit){
        if(blocked||!alive())return
        if(outgoing!=null)return
        val (snapshot,revision)=try {
            check(!failed)
            pending(sent)?:return
        } catch(_:Exception) {
            // No transfer id exists when the store itself cannot be opened.
            // Tell the other side once, without tearing down file transfers.
            block()
            if(alive())send(packet("error","store"))
            return
        }
        val id=UUID.randomUUID().toString().let{if(history)it else it.replace("-","")}
        val size=count(snapshot)
        val start=header(snapshot).put("kind",prefix+"begin").put("id",id).put("count",size)
        if(!alive())return
        step(OFFER,size.toLong())
        outgoing=snapshot
        outgoingId=id
        offered=revision
        send(start)
    }

    @Synchronized fun receive(item:JSONObject,send:(JSONObject)->Unit){
        if(blocked||!alive())return
        val id=item.optString("id")
        if(id.length !in 1..64)return
        val kind=item.optString("kind")
        if(!kind.startsWith(prefix))return
        val action=kind.substring(prefix.length)
        // Delayed replies to earlier offers must not change this connection.
        when(action){
            "error"->{if(id=="store"||id==incomingId||id==outgoingId)block();return}
            "next","done"->if(id!=outgoingId)return
            "row","end"->if(id!=incomingId)return
            "begin"->Unit
            else->return
        }
        val response=try{
            check(!failed)
            when(action){
                "begin"->{
                    step(BEGIN,item.number("count"),if(history)1L else item.number("version"))
                    if(coordinated) {
                        responseTo=item.getString("accepted")
                        require(responseTo.length in 1..64)
                    }
                    incoming=open(item)
                    incomingId=id
                    packet("next",id).put("index",0)
                }
                "next"->{
                    val index=item.number("index")
                    if(step(NEXT,index))packet("end",id)
                    else packet("row",id).put("index",index).put("row",row(checkNotNull(outgoing),index.toInt()))
                }
                "row"->{
                    val state=checkNotNull(incoming)
                    val index=item.number("index")
                    val cost=append(state,item.getJSONObject("row"))
                    step(ROW,index,cost)
                    packet("next",id).put("index",count(state))
                }
                "end"->{
                    step(END)
                    if(!alive())return
                    val snapshot=checkNotNull(incoming)
                    val reply=packet("done",id)
                    if(coordinated){
                        val current=if(outgoing==null && responseTo==acceptedId && sent>=0)
                            commitReply(snapshot,sent) else null
                        reply.put("applied",current!=null)
                        if(current!=null)sent=current
                        else if(outgoing==null && responseTo==acceptedId)sent=-1
                    }else commit(snapshot)
                    incoming=null
                    incomingId=""
                    reply
                }
                else->{
                    step(DONE)
                    acknowledged(checkNotNull(outgoing))
                    acceptedId=outgoingId
                    sent=offered
                    outgoing=null
                    outgoingId=""
                    return
                }
            }
        }catch(_:Exception){
            block()
            packet("error",id)
        }
        if(alive())send(response)
    }

    private companion object {
        const val OFFER=0
        const val NEXT=1
        const val DONE=2
        const val BEGIN=3
        const val ROW=4
        const val END=5
    }
}
