package dev.mori

/** Only the current peer's unconfirmed receipts compete for a watch frame.
 * All calls are made under the receiver's existing monitor. No timer, thread,
 * URI grant or second history is created to retry them. */
internal class ReceiptRotation {
    private data class Delay(val failures:Int,val until:Long)
    private val delayed=linkedMapOf<String,Delay>()
    private var owner=""
    private var previous:String?=null
    private var pending=emptyList<ReceivedFile>()

    fun replace(rows:List<ReceivedFile>){
        pending=rows.filterNot{it.confirmed}
        if(pending.isEmpty())reset()
    }
    fun reset(){
        previous=null
        delayed.clear()
        owner=""
    }

    fun take(peer:String,now:Long,offered:String?,receiving:String?):List<ReceivedFile>{
        if(peer.isEmpty()||pending.isEmpty())return emptyList()
        if(owner!=peer){reset();owner=peer}
        val start=previous?.let{id->pending.indexOfFirst{it.peer==peer&&it.id==id}+1}?:0
        val ready=ArrayList<ReceivedFile>(8)
        for(offset in pending.indices){
            val row=pending[(start+offset)%pending.size]
            if(row.peer!=peer||row.id==offered||row.id==receiving)continue
            if((delayed[row.id]?.until?:0L)>now)continue
            ready.add(row)
            if(ready.size==8)break
        }
        if(ready.isNotEmpty())previous=ready.last().id
        return ready
    }

    fun failed(peer:String,id:String,now:Long){
        if(owner!=peer)return
        val n=((delayed.remove(id)?.failures?:0)+1).coerceAtMost(6)
        delayed[id]=Delay(n,now+(15_000L shl (n-1)))
        while(delayed.size>64)delayed.remove(delayed.keys.first())
    }
}

internal fun List<ReceivedFile>.acknowledge(peer:String,proofs:Map<String,String>):List<ReceivedFile>{
    var updated:MutableList<ReceivedFile>?=null
    forEachIndexed{index,row->
        if(!row.confirmed && (row.peer.isEmpty()||row.peer==peer) && proofs[row.id]==row.hash){
            if(updated==null)updated=toMutableList()
            updated!![index]=row.copy(confirmed=true)
        }
    }
    return updated?:this
}
