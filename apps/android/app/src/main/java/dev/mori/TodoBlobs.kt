package dev.mori

import android.content.Context
import kotlinx.coroutines.*
import org.json.JSONObject
import java.io.*

internal class TodoBlobs(
 private val context: Context,
 private val store: TodoStore,
 private val exchange: TodoExchange,
 private val valid: () -> Boolean
) : Closeable {
 private val session=ReconnectSession()
 @Volatile private var closed=false
 override fun close(){closed=true;session.close()}
 private fun guard(){session.check();check(!closed&&valid()&&!exchange.blocked){"todo_inactive"}}
 suspend fun run(){
  var seen = -1L
  var rows = emptyList<TodoRow>()
  val nextCheck = mutableMapOf<String, Long>()
  while (currentCoroutineContext().isActive && !closed && valid() && !store.failed && !exchange.blocked) {
   store.changedMetadata(seen)?.let { (snapshot, revision) ->
    val updated = snapshot.visible().filter { it.kind == "attachment" }
    val previous = rows.associate { it.id to it.text("sha") }
    nextCheck.keys.retainAll(updated.filter { previous[it.id] == it.text("sha") }.map { it.id }.toSet())
    rows = updated
    seen = revision
   }
   for (row in rows) {
    currentCoroutineContext().ensureActive()
    guard()
    if (!exchange.knowsAttachment(row)) continue
    if (android.os.SystemClock.elapsedRealtime() < (nextCheck[row.id] ?: 0)) continue
    try {
     transfer(row)
     nextCheck[row.id] = android.os.SystemClock.elapsedRealtime() + 30_000
    } catch (e: CancellationException) {
     throw e
    } catch (_: Exception) {
     if (!closed && valid() && store.attachment(row.id, row.text("sha")) != null) {
      store.status(row.id, "等待重试 · 请检查连接和剩余空间")
      nextCheck[row.id] = android.os.SystemClock.elapsedRealtime() + 10_000
     }
    } finally {
     session.release()
    }
   }
   delay(1500)
  }
 }
 private fun transfer(expected:TodoRow){
  store.blobGate.lock();try{
   guard();val row=current(expected);val file=store.blob(row.id);val part=File(file.path+".part");val size=row.number("size");val sha=row.text("sha")
   val(pair,tls)=PeerConnector.open(context,20000,session);tls.use{
    guard();check(transferPeer(pair)==store.peer){"todo_peer"}
    Transport.write(tls,Transport.request(pair,"todo_blob"));Transport.write(tls,JSONObject().put("id",row.id).put("sha",sha));val hello=Transport.read(tls);Transport.requireOk(hello);check(hello.getLong("size")==size&&hello.getString("sha")==sha)
    val local=store.has(row);val remote=hello.getBoolean("have")
    if(local&&remote){Transport.write(tls,JSONObject().put("mode","confirm"));Transport.requireOk(Transport.read(tls));current(row);store.confirm(row.id,sha);return}
    store.forget(row.id)
    if(!local&&!remote){Transport.write(tls,JSONObject().put("mode","missing"));Transport.requireOk(Transport.read(tls));store.status(row.id,"附件尚未送达，请连接最初保存它的设备");return}
    if(local){
     store.status(row.id,"正在保存到电脑…");Transport.write(tls,JSONObject().put("mode","upload"));val resume=Transport.read(tls);Transport.requireOk(resume);var offset=resume.getLong("offset");require(offset in 0..size)
     if(offset>0&&hash(file,offset){current(row)}!=resume.getString("prefix"))offset=0
     Transport.write(tls,JSONObject().put("offset",offset));val ack=Transport.read(tls);Transport.requireOk(ack);check(ack.getLong("offset")==offset)
     FileInputStream(file).use{input->input.channel.position(offset);copy(input,tls.outputStream,size-offset){current(row)}}
     Transport.requireOk(Transport.read(tls));current(row);store.confirm(row.id,sha)
    }else{
     file.parentFile!!.mkdirs();var offset=if(part.isFile)part.length()else 0L;if(offset>size){check(part.delete());offset=0}
     check(store.bytes()+size-offset<=TodoStore.STORAGE_LIMIT){"todo_capacity"};store.status(row.id,"正在保存到手机…")
     val prefix=if(offset>0)hash(part,offset){current(row)}else ""
     Transport.write(tls,JSONObject().put("mode","download").put("offset",offset).put("prefix",prefix));val ack=Transport.read(tls);Transport.requireOk(ack);val chosen=ack.getLong("offset");check(chosen==0L||chosen==offset)
     RandomAccessFile(part,"rw").use{out->out.setLength(chosen);out.seek(chosen);val output=object:OutputStream(){override fun write(b:Int)=out.write(b);override fun write(b:ByteArray,off:Int,len:Int)=out.write(b,off,len)};copy(tls.inputStream,output,size-chosen){current(row)};out.fd.sync()}
     if(hash(part,size){current(row)}!=sha){part.delete();error("todo_hash")}
     synchronized(Bridge){guard();store.commitBlob(row,part){current(row)}}
     Transport.write(tls,JSONObject().put("saved",true));Transport.requireOk(Transport.read(tls));current(row);store.confirm(row.id,sha)
    }
   }
  }finally{store.blobGate.unlock()}
 }
 private fun current(expected:TodoRow):TodoRow {guard();return store.attachment(expected.id,expected.text("sha"))?.takeIf{it.number("size")==expected.number("size")}?:error("todo_removed")}
 companion object {
  internal fun hash(file:File,length:Long,guard:()->Unit={}):String=
    file.inputStream().use{MoriStream.hash(it,length,false,guard)}
  internal fun copy(input:InputStream,output:OutputStream,length:Long,guard:()->Unit={}){
    // Validate the row after each potentially blocking read, immediately
    // before writing to disk or the peer. Also cover empty transfers.
    MoriStream.copy(input,output,length,writing=guard)
    guard()
  }
 }
}
