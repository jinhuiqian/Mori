package dev.mori
import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONArray
import org.json.JSONObject
internal data class ReceiveFailure(val id:String,val peer:String,val name:String,val hash:String,val size:Long,val reason:String,val at:Long=System.currentTimeMillis(),val retrying:Boolean=false){val message:String get()=when(reason){"file_space"->"手机空间不足，清理后重试";"file_hash"->"文件校验失败，可重试原件";"file_permission"->"系统未允许保存，请检查权限";"file_missing","file_source","file_state"->"电脑上的任务或副本已变化，请在电脑处理";"retry_unavailable"->"重试未确认，请连接电脑后再试";else->"文件未能保存，请检查存储后重试"}}
internal fun ReceiveFailure.belongsTo(owner:String,filename:String,bytes:Long,digest:String):Boolean =
 peer==owner && name==filename && size==bytes && hash==digest

internal object ReceiveFailures {
 val visible=MutableStateFlow<List<ReceiveFailure>>(emptyList());private var rows:List<ReceiveFailure>?=null
 @Synchronized fun load(c:Context){if(rows==null)rows=runCatching{val a=JSONArray(c.getSharedPreferences("receive_failures",0).getString("items","[]"));(0 until a.length()).mapNotNull{n->runCatching{val x=a.getJSONObject(n);ReceiveFailure(x.getString("id"),x.getString("peer"),x.getString("name"),x.getString("hash"),x.getLong("size"),x.getString("reason"),x.optLong("at")).takeIf{it.id.matches(Regex("[0-9a-f]{32}"))&&it.peer.matches(Regex("[0-9A-F]{64}"))&&it.hash.matches(Regex("[0-9A-F]{64}"))&&it.name.length<=180&&it.size in 0..FileTransferService.MAX_SIZE}}.getOrNull()}}.getOrDefault(emptyList());refresh(c)}
 private fun refresh(c:Context){val peer=runCatching{transferPeer(c)}.getOrDefault("");visible.value=rows.orEmpty().filter{it.peer==peer}.sortedByDescending{it.at}}
 private fun save(c:Context){val a=JSONArray();rows.orEmpty().forEach{a.put(JSONObject().put("id",it.id).put("peer",it.peer).put("name",it.name).put("hash",it.hash).put("size",it.size).put("reason",it.reason).put("at",it.at))};runCatching{c.getSharedPreferences("receive_failures",0).edit().putString("items",a.toString()).commit()};refresh(c)}
 @Synchronized fun get(c:Context,id:String):ReceiveFailure?{load(c);return visible.value.firstOrNull{it.id==id}}
 @Synchronized fun has(c:Context,id:String,peer:String):Boolean{load(c);return rows.orEmpty().any{it.id==id&&it.peer==peer}}
 @Synchronized fun put(c:Context,f:ReceiveFailure){load(c);rows=listOf(f)+rows.orEmpty().filterNot{it.id==f.id&&it.peer==f.peer};save(c)}
 @Synchronized fun remove(c:Context,id:String,peer:String){load(c);val filtered=rows.orEmpty().filterNot{it.id==id&&it.peer==peer};if(filtered.size==rows.orEmpty().size)return;rows=filtered;save(c)}
 @Synchronized fun beginRetry(c:Context,f:ReceiveFailure):Boolean{
  load(c)
  if(f.retrying || rows.orEmpty().any{it.id==f.id && it.peer==f.peer && it!=f})return false
  rows=listOf(f.copy(retrying=true))+rows.orEmpty().filterNot{it.id==f.id && it.peer==f.peer}
  refresh(c)
  return true
 }
 // A receipt can overtake the retry response. Never recreate a cancelled
 // failure or replace a newer one after the download has already begun.
 @Synchronized fun completeRetry(c:Context,original:ReceiveFailure,wire:String?):Boolean{
  load(c)
  val expected=original.copy(retrying=true)
  if(expected !in rows.orEmpty())return false
  val updated=if(wire==null) original.copy(reason="retry_unavailable",retrying=false)
              else expected.copy(id=wire)
  rows=rows.orEmpty().map{if(it==expected)updated else it}
  save(c)
  return true
 }
 @Synchronized fun removeCompleted(c:Context,receipts:List<ReceivedFile>){
  load(c)
  if(rows.isNullOrEmpty()||receipts.isEmpty())return
  val failed=rows.orEmpty().mapTo(mutableSetOf()){it.peer to it.id}
  for(item in receipts)failed.remove(item.peer to item.id)
  val rest=rows.orEmpty().filter{(it.peer to it.id) in failed}
  if(rest.size!=rows.orEmpty().size){rows=rest;save(c)}
 }
 @Synchronized fun clearView(){rows=rows?.map{it.copy(retrying=false)};visible.value=emptyList()}
}
internal object ReceiveErrors {
 fun code(e:Exception):String{val declared=(e as? BridgeFailure)?.code;if(declared=="file_space"||declared=="file_hash")return declared;if(declared=="FILE_STATE")return "file_state";if(e is SecurityException)return "file_permission";var cause:Throwable?=e;repeat(8){val current=cause?:return@repeat;if(current is android.system.ErrnoException&&current.errno==android.system.OsConstants.ENOSPC)return "file_space";if(current.message?.contains("ENOSPC")==true)return "file_space";cause=current.cause};return if(declared=="file_source"||declared=="file_missing")declared else "file_io"}
 fun transient(e:Exception,stage:String)=MoriTransfer.incomingTransient(
  (e as? BridgeFailure)?.code.orEmpty(),e is java.io.IOException&&stage=="network",code(e)=="file_space"
 )
}
