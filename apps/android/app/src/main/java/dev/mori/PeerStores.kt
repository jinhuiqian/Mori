package dev.mori

import java.lang.ref.WeakReference

/** Keep the most recent workspace warm. A still active observer or transfer
 * can reuse its exact store on a quick switch back, without retaining every
 * paired computer's entire history indefinitely. */
internal class PeerStores<T:Any>{
    private val handles=mutableMapOf<String,WeakReference<T>>()
    private var recent:T?=null

    @Synchronized fun get(peer:String,create:()->T):T{
        require(peer.length==64 && peer.all{it in '0'..'9'||it in 'a'..'f'||it in 'A'..'F'})
        val value=handles[peer]?.get()?:run{
            handles.entries.removeAll{it.value.get()==null}
            create().also{handles[peer]=WeakReference(it)}
        }
        recent=value
        return value
    }

    @Synchronized fun release(){recent=null}
}
