package dev.mori

import java.lang.ref.WeakReference
import java.time.LocalDate

/** One bounded, read-only projection per visible workspace. No bitmaps, editor
 * values, revealed clipboard text, key material or extra observers. The cache
 * instance is replaced on pause so a late completion cannot repopulate it. */
internal class VisibleWorkspacePages {
    class Tasks(store:TodoStore,val day:LocalDate,val view:TodayTodo.Projection,
        val assets:Map<String,List<TaskAsset>>,val details:Map<String,TaskExtras>,val counts:Pair<Int,Int>){
        val source=WeakReference(store)
    }
    class History(store:ClipboardHistoryStore,val value:ClipPage,val at:Long){
        val source=WeakReference(store)
    }
    class Files(val received:List<ReceivedFile>,val sent:List<SentFile>,val revision:Long,val index:TransferIndex)

    private var daily:Tasks?=null
    private var history:History?=null
    private var files:Files?=null

    fun tasks(iso:String,today:LocalDate):Tasks?=daily?.takeIf{
        it.view.day==iso&&it.day==today&&it.source.get()?.revision==it.view.revision
    }
    fun retain(value:Tasks){
        daily=value.takeIf{it.view.entries.size<=100&&it.assets.values.sumOf{a->a.size}<=100&&
            it.view.entries.sumOf{r->r.text.length}<=65536}
    }
    fun clips(query:String,type:Int,limit:Int,now:Long):History?{
        if(query.isNotEmpty()||type!=0||limit!=30)return null
        return history?.takeIf{now-it.at in 0L until 30000L && it.source.get()?.revision==it.value.revision}
    }
    fun retain(value:History){
        // In addition to the preview model's own masking, reject any result
        // that includes protected records rather than keeping its metadata.
        history=value.takeIf{it.value.rows.size<=30&&it.value.rows.none{r->r.secret}}
    }
    fun transfers(received:List<ReceivedFile>,sent:List<SentFile>,revision:Long):TransferIndex?=
        files?.takeIf{it.revision==revision&&it.received===received&&it.sent===sent}?.index
    fun retain(value:Files){
        files=value.takeIf{!it.index.error&&!it.index.loading&&it.received.size+it.sent.size+it.index.jobs.size<=160}
    }
}
