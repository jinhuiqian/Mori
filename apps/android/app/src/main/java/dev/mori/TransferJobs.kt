package dev.mori
import android.content.Context
import org.json.JSONObject
import java.io.File
import java.util.UUID

internal fun transferPeer(c:Context)=transferPeer(Bridge.config(c))
internal fun transferPeer(pair:PairConfig)=pair.identity
internal fun hashFile(file:File,limit:Long=file.length(),guard:()->Unit={}):String=
    file.inputStream().use{MoriStream.hash(it,limit,guard=guard)}
internal fun hashPrefix(input:java.io.InputStream,limit:Long,guard:()->Unit={}):String=
    MoriStream.hash(input,limit,guard=guard)
internal data class OutgoingJob(val id:String,val wire:String,val peer:String,val name:String,val size:Long,val hash:String,val phase:String="queued",val error:String="",val updated:Long=System.currentTimeMillis(),val camera:Boolean=false)
internal fun OutgoingJob.fileOffer(restart: Boolean): JSONObject = JSONObject()
 .put("id", wire).put("name", name).put("size", size).put("sha256", hash)
 .put("restart", restart).apply { if (camera) put("camera", true) }

internal object OutgoingJobs {
 internal val changes=kotlinx.coroutines.flow.MutableStateFlow(0L)
 private const val RECHECK_NANOS=15_000_000_000L

 private class Index(val directory:File,var stamp:Long,val loadedAt:Long,val rows:MutableMap<String,OutgoingJob>){
  var snapshot:List<OutgoingJob>?=null
  fun all()=snapshot?:rows.values.toList().also{snapshot=it}
 }
 private var index:Index?=null
 private fun root(c:Context)=File(c.filesDir,"outgoing-transfers")

 @Synchronized fun all(c:Context):List<OutgoingJob> {
  val directory=root(c)
  val now=System.nanoTime()
  val stamp=directory.lastModified()
  index?.takeIf{it.directory==directory&&it.stamp==stamp&&now-it.loadedAt<RECHECK_NANOS}?.let{return it.all()}
  val files=directory.listFiles{file->file.extension=="json"}
  if(files==null){index=null;return emptyList()}
  // The app updates its index on commit. Recheck the directory for restored or removed files.
  val base=c.filesDir
  val rows=files.mapNotNull{MoriJournal.readOutgoing(base,it.nameWithoutExtension)}.associateByTo(linkedMapOf()){it.id}
  return Index(directory,stamp,now,rows).also{index=it}.all()
 }
 fun pending(c:Context):List<OutgoingJob>{
  val jobs=all(c)
  if(jobs.isEmpty())return emptyList()
  val peer=transferPeer(c)
  return jobs.filter{it.peer==peer && it.phase in setOf("queued","sending","paused")}.sortedBy{it.updated}
 }
 @Synchronized fun get(c:Context,id:String)=MoriJournal.readOutgoing(c.filesDir,id)
 @Synchronized fun save(c:Context,row:OutgoingJob){
  val directory=root(c)
  val cached=index?.takeIf{it.directory==directory&&it.stamp==directory.lastModified()}
  MoriJournal.write(c.filesDir,row)
  changes.value++
  if(cached!=null){
   cached.rows[row.id]=row
   cached.stamp=directory.lastModified()
   cached.snapshot=null
  }
 }
 @Synchronized fun cancelMembers(c:Context,members:SendMembers,target:OutgoingJob?):Boolean{
  var stoppedTarget=false
  for(candidate in all(c)){
   if(!members.owns(candidate))continue
   val latest=get(c,candidate.id)?:continue
   if(!members.owns(latest))continue
   val saved=mark(c,latest,"cancelled")
   if(saved.phase=="cancelled"&&target!=null&&target.id==saved.id&&target.wire==saved.wire)stoppedTarget=true
  }
  return stoppedTarget
 }
 @Synchronized fun beginSending(c:Context,row:OutgoingJob):Boolean {
  if(!row.canBegin(get(c,row.id)))return false
  return mark(c,row,"sending").phase=="sending"
 }
 @Synchronized fun mark(c:Context,row:OutgoingJob,phase:String,error:String=""):OutgoingJob{val current=get(c,row.id)?:row;if(!MoriTransfer.mayMark(current.phase, phase, current.peer==row.peer, current.wire==row.wire, current.error=="原电脑任务，请重新选择发送"))return current;val next=current.copy(phase=phase,error=error,updated=System.currentTimeMillis());save(c,next);runCatching{SentFiles.mark(c,row.id,when(phase){"sent"->"已发送";"cancelled"->"已取消";"failed"->error.ifBlank{"发送失败"};"paused"->"等待连接 · 自动续传";"sending"->"正在发送";else->"等待发送"})};return next}
 @Synchronized fun remove(c:Context,id:String){val row=get(c,id)?:throw BridgeFailure("FILE_MISSING","记录已移除。");if(row.phase !in setOf("sent","failed","cancelled")||id in SentFiles.inUse)throw BridgeFailure("FILE_BUSY","请先完成或取消传输。");save(c,row.copy(phase="removed"));try{SentFiles.remove(c,id)}catch(e:Exception){save(c,row);throw e}}
 @Synchronized fun create(c:Context,id:String,name:String,size:Long,hash:String,peer:String=transferPeer(c),camera:Boolean=false):OutgoingJob {val row=OutgoingJob(id,id.replace("-",""),peer,name,size,hash,camera=camera);save(c,row);return row}
 fun retry(c:Context,id:String,guard:()->Unit={},allowed:()->Boolean={true}){
  val visit=Bridge.presentationGeneration.get()
  fun current(){
   guard()
   if(visit!=Bridge.presentationGeneration.get())throw BridgeFailure("PAIR_CHANGED","电脑已切换，请重新选择。")
  }
  SentFiles.load(c)
  val check=synchronized(Bridge){
   current()
   if(!allowed())throw BridgeFailure("PAIR_CHANGED","设备或窗口已变化。")
   if(id in SentFiles.inUse)throw BridgeFailure("FILE_BUSY","这项传输正在使用文件。")
   val original=SentFiles.files.value.firstOrNull{it.id==id}
    ?:throw BridgeFailure("FILE_MISSING","本机副本已删除，请重新选择文件。")
   val file=SentFiles.originalFile(c,original)
    ?:throw BridgeFailure("FILE_MISSING","本机副本已删除，请重新选择文件。")
   OutgoingRetry(original,file,transferPeer(c),get(c,id))
  }
  // Hash up to 1 GiB off the shared pairing and job locks. A receipt,
  // automatic resume, or peer change may have arrived during this read.
  // The full eligibility check can read the journal. Poll only the caller
  // and visit token per block, then revalidate the row before committing.
  val queued=check.verify(::current)
  synchronized(Bridge){
   current()
   if(!allowed())throw BridgeFailure("PAIR_CHANGED","设备或窗口已变化。")
   val peer=transferPeer(c)
   synchronized(this){
    val retained=SentFiles.files.value.firstOrNull{it.id==id}
    check.validateCommit(peer,get(c,id),retained,id in SentFiles.inUse)
    save(c,queued)
    runCatching{SentFiles.mark(c,id,"等待发送")}
   }
  }
 }
 fun pauseOtherPeers(c:Context,newPeer:String){all(c).filter{it.peer!=newPeer&&it.phase in setOf("queued","sending")}.forEach{mark(c,it,"paused")}}
 fun pairChanged(c:Context,newPeer:String){all(c).filter{it.peer!=newPeer&&it.phase in setOf("queued","sending","paused")}.forEach{mark(c,it,"failed","原电脑任务，请重新选择发送")}}
 fun canRetry(c:Context,id:String)=get(c,id)?.let{canRetryOutgoing(it.phase,true,id in SentFiles.inUse)}?:false
}
