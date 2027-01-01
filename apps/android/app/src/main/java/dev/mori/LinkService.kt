package dev.mori

import android.content.Context

/** The Rust plan consumes only ownership, connectivity and generation facts. */
internal object LinkService {
    private const val OPEN=0
    private const val RESTORE=2
    private const val RECOVER=3
    private const val RECHECK=4

    fun restore(wanted:Boolean,paired:Boolean,permission:Boolean,running:Boolean):Boolean{
        val flags=(if(running)2 else 0) or (if(wanted)4 else 0) or (if(paired)8 else 0) or (if(permission)16 else 0)
        return MoriLink.service(RESTORE,flags,0,0) and 128!=0
    }

    private fun step(c:Context,event:Int,epoch:Long,wake:Boolean):Int{
        val peer=RememberedComputers.active.value
        val watch=UpdateManager.connection
        val bits=(if(ForegroundConnection.active)1 else 0) or
            (if(BackgroundSyncService.running.value)2 else 0) or
            (if(BackgroundSyncService.wanted(c))4 else 0) or
            (if(Bridge.paired(c))8 else 0) or
            (if(PeerNetworkMonitor.availability.value)32 else 0) or
            (if(watch.connected)64 else 0) or
            (if(CompanionLink.connectedTo(c))128 else 0) or
            (if(peer.isNotEmpty()&&watch.peer==peer)256 else 0) or
            (if(wake)512 else 0)
        return MoriLink.service(event,bits,watch.generation,epoch)
    }

    fun refresh(c:Context,background:Boolean,wake:Boolean){
        val epoch=Bridge.presentationGeneration.get()
        var next=step(c,if(background)RECOVER else OPEN,epoch,wake)
        if(next==0)return
        if(next and 1!=0)PeerNetworkMonitor.start(c)
        if(next and 2!=0){
            PeerNetworkMonitor.refresh(c)
            next=step(c,RECHECK,epoch,wake)
        }
        if(epoch!=Bridge.presentationGeneration.get()||
            !ForegroundConnection.active&&!BackgroundSyncService.running.value)return
        if(next and 4!=0){
            runCatching{DevicePresence.refresh(c)}.onFailure{Diagnostics.record(c,"CONNECTION_RECOVERY_RETRY")}
        }
        if(next and 8!=0)UpdateManager.startWatch(c)
        if(next and 16!=0)CompanionLink.start(c)
        if(next and 32!=0)ReconnectWake.signal()
    }
}
