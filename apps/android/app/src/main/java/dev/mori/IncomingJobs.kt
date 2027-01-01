package dev.mori
import android.content.Context
import android.net.Uri
import java.io.File
internal data class IncomingJob(val id:String,val peer:String,val name:String,val size:Long,val hash:String,val uri:String,val published:Boolean=false,val at:Long=System.currentTimeMillis())
internal object IncomingJobs {
 @Synchronized fun all(c:Context):List<IncomingJob>{
  val base=c.filesDir
  return File(base,"incoming-transfers").listFiles{f->f.extension=="json"}
   ?.mapNotNull{MoriJournal.readIncoming(base,it.nameWithoutExtension)}.orEmpty()
 }
 @Synchronized fun get(c:Context,id:String,peer:String)=MoriJournal.readIncoming(c.filesDir,"$peer-$id")
 @Synchronized fun save(c:Context,j:IncomingJob)=MoriJournal.write(c.filesDir,j)
 @Synchronized fun remove(c:Context,j:IncomingJob)=MoriJournal.retire(c.filesDir,j)
 // The old and new transport IDs share bytes only for an explicitly linked
 // retry. Commit the replacement before retiring the exact old journal entry.
 // Replaying the same offer after a process stop finishes either half.
 @Synchronized fun adoptRetry(base:File,previous:String,id:String,peer:String,name:String,size:Long,hash:String):Boolean{
  if(previous==id||!previous.matches(Regex("[0-9a-f]{32}")))return false
  val old=MoriJournal.readIncoming(base,"$peer-$previous")?:return false
  if(old.published||old.name!=name||old.hash!=hash||old.size!=size)return false
  val next=old.copy(id=id)
  val current=MoriJournal.readIncoming(base,"$peer-$id")
  if(current==null)MoriJournal.write(base,next)
  else if(current!=next)return false
  check(MoriJournal.retire(base,old))
  return true
 }
 // Downloads can add a collision suffix. Show the name the user can
 // actually find in the system Files app, without changing the wire name.
 fun publishedName(c:Context,j:IncomingJob):String = runCatching {
  val name=android.provider.OpenableColumns.DISPLAY_NAME
  c.contentResolver.query(Uri.parse(j.uri),arrayOf(name),null,null,null)?.use{
   if(it.moveToFirst())it.getString(0) else null
  }?.takeIf{it.isNotBlank() && it.length<=255 && it.none{ch->ch=='/'||ch=='\\'||ch.code<32}}
 }.getOrNull()?:j.name
 fun length(c:Context,j:IncomingJob):Long{
  val size=c.contentResolver.openFileDescriptor(Uri.parse(j.uri),"r")?.use{it.statSize}
  return size?.takeIf{it>=0}?:throw java.io.IOException("Download length unavailable")
 }
 // Only retire a missing staging entry after a second, successful lookup.
 // Provider restarts and lost permissions must not cause a delete or truncate.
 fun resumeLength(c:Context,j:IncomingJob):Long?{
  check(!j.published)
  return try{length(c,j)}catch(e:java.io.FileNotFoundException){
   val absent=c.contentResolver.query(Uri.parse(j.uri),arrayOf(android.provider.BaseColumns._ID),null,null,null)
    ?.use{it.count==0}?:false
   if(!absent||!remove(c,j))throw e
   null
  }
 }
 fun truncate(c:Context,j:IncomingJob){c.contentResolver.openFileDescriptor(Uri.parse(j.uri),"rw")!!.use{android.system.Os.ftruncate(it.fileDescriptor,0)}}
 @Synchronized fun discard(c:Context,j:IncomingJob){
  if(j.published||get(c,j.id,j.peer)!=j)return
  // A crash during retry handoff may have left two journal entries for
  // one pending URI. A late cancellation must not delete the newer one.
  if(all(c).none{it!=j && it.uri==j.uri})c.contentResolver.delete(Uri.parse(j.uri),null,null)
  remove(c,j)
 }
}
