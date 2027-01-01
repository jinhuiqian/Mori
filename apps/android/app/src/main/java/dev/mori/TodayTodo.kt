package dev.mori

import org.json.JSONObject
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId

/** Read-only daily projection shared by the launcher and its action validator. */
internal object TodayTodo {
 data class Entry(val key:String,val kind:String,val id:String,val text:String,val done:Boolean,val canToggle:Boolean,val depth:Int=0,val item:String="",val ruleKey:String="",val scheduleKey:String="",val checksDone:Int=0,val checksTotal:Int=0,val skipped:Boolean=false,val due:Long?=null,val version:String="",val formatting:List<TodoMarkup.Run> = emptyList()) {
  fun map():Map<String,Any?> = mapOf("key" to key,"kind" to kind,"id" to id,"item" to item.takeIf{it.isNotEmpty()},"text" to text,"done" to done,"canToggle" to canToggle,"depth" to depth,"ruleKey" to ruleKey,"scheduleKey" to scheduleKey,"checksDone" to checksDone,"checksTotal" to checksTotal,"skipped" to skipped)
 }
 internal fun version(vararg values:Any?):String {
  val source=values.joinToString("\u0000"){it?.toString()?:""}.toByteArray(Charsets.UTF_8)
  val digest=java.security.MessageDigest.getInstance("SHA-256").digest(source)
  val hex="0123456789abcdef"
  return buildString(digest.size*2){for(b in digest){append(hex[(b.toInt() ushr 4) and 15]);append(hex[b.toInt() and 15])}}
 }
 data class Projection(val day:String,val revision:Long,val entries:List<Entry>,val paired:Boolean=true,val locked:Boolean=false,val error:String?=null) {
  val total get()=entries.count{it.depth==0}
  val completed get()=entries.count{it.depth==0&&it.done}
  fun map():Map<String,Any?> = mapOf("day" to day,"revision" to revision,"entries" to entries.map{it.map()},"total" to total,"completed" to completed,"paired" to paired,"locked" to locked,"error" to error)
 }
 fun project(state:TodoState,day:String,revision:Long=state.clock,zone:ZoneId=ZoneId.systemDefault()) =
  Projection(day,revision,MoriToday.entries(state,day,revision,zone))
 internal fun dayRanks(state:TodoState,day:String): Map<String,Int> {
  val order=state.find("order_"+day.replace("-",""))?.fields?.get("sequence")?.value as? org.json.JSONArray ?: return emptyMap()
  return (0 until order.length()).associate{order.getString(it) to it}
 }
 /** Desired-state writes preserve the sync schema, including reversible occurrence completion. */
 fun apply(state:TodoState,day:String,key:String,done:Boolean,zone:ZoneId=ZoneId.systemDefault(),now:Long=System.currentTimeMillis(),expectedVersion:String?=null):Boolean {
  val entry=MoriToday.entry(state,day,key,zone)?:error("当天安排已变化。")
  check(expectedVersion==null||entry.version==expectedVersion){"记录已更新，请刷新后重试。"}
  check(entry.canToggle){"请在应用中编辑此记录。"}
  if(entry.done==done)return false
  when(entry.kind){
   "check"->TodoChecklist.apply(state,JSONObject().put("id",entry.id).put("day",day).put("ruleKey",entry.ruleKey).put("item",entry.item).put("done",done),"check")
   "routine"->state.patch(TodoRoutines.dayId(entry.id,day),"routineDay",JSONObject().put("parent",entry.id).put("day",day).put("resolution",JSONObject().put("action",if(done)"complete"else"pending").put("at",now)),0)
   else->{val row=state.find(entry.id)!!;if(entry.due!=null&&row.obj("schedule")!!.getString("repeat")!="once"){
    if(!done&&row.flag("done"))state.patch(entry.id,"item",JSONObject().put("done",false),0)
    state.patch(TodoState.occurrenceId(row,entry.due),"occurrence",JSONObject().put("parent",entry.id).put("due",entry.due).put("resolution",JSONObject().put("action",if(done)"complete"else"snooze").put("at",if(done)now else entry.due)),0)
   }else{
    state.patch(entry.id,"item",JSONObject().put("done",done),0)
    // A one-off alarm may also have a completed occurrence; restore that reminder on undo.
    if(!done&&entry.due!=null&&state.find(TodoState.occurrenceId(row,entry.due))?.obj("resolution")?.optString("action")=="complete")state.patch(TodoState.occurrenceId(row,entry.due),"occurrence",JSONObject().put("parent",entry.id).put("due",entry.due).put("resolution",JSONObject().put("action","snooze").put("at",entry.due)),0)
   }}
  };return true
 }
 fun today(now:Long=System.currentTimeMillis(),zone:ZoneId=ZoneId.systemDefault())=Instant.ofEpochMilli(now).atZone(zone).toLocalDate().toString()
 /** Collection identity excludes position, content and completion versions. */
 fun stableId(day:String,key:String):Long {
  val digest=java.security.MessageDigest.getInstance("SHA-256").digest((day+"\u0000"+key).toByteArray(Charsets.UTF_8))
  return java.nio.ByteBuffer.wrap(digest).long and Long.MAX_VALUE
 }
 /** Kept pure so stale instance/peer/day/version handling is testable without Android. */
 fun accepts(widget:Int,active:Set<Int>,nonce:String,currentNonce:String,peer:String,currentPeer:String,day:String,today:String,revision:Long,currentRevision:Long,generation:Long,currentGeneration:Long,locked:Boolean): Boolean {
  var flags=if(widget in active)1 else 0
  if(nonce.isNotEmpty()&&nonce==currentNonce)flags=flags or 2
  if(peer.isNotEmpty()&&peer==currentPeer)flags=flags or 4
  if(day==today)flags=flags or 8
  if(!locked)flags=flags or 16
  return MoriToday.accepts(flags,revision,currentRevision,generation,currentGeneration)
 }
}
