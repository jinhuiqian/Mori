package dev.mori

import org.json.JSONObject
import org.json.JSONArray
import java.util.UUID

internal object TodoActions {
 fun save(store:TodoStore,args:JSONObject,actor:Int=0):String {
  val id=args.optString("id").ifEmpty{UUID.randomUUID().toString().replace("-","")};val kind=args.optString("kind","item");require(kind in setOf("item","mark")){"记录类型无效。"}
  val supplied=args.getJSONObject("patch");val allowed=if(kind=="item")setOf("content","title","body","type","schedule","done")else setOf("title","day","color");val patch=JSONObject()
  supplied.keys().forEach{k->require(k in allowed){"不支持修改此字段。"};patch.put(k,supplied.get(k))}
  if(patch.has("content")){val text=patch.getString("content").trim();require(text.length in 1..8448){"请填写内容，最多 8448 个字符。"};var length=minOf(240,text.length);if(length<text.length&&text[length-1].isHighSurrogate())length--;patch.put("content",text).put("title",text.take(length)).put("body","")}
  store.update{s->
   if(s.find(id)==null){patch.put("created",System.currentTimeMillis());if(kind=="item"){if(!patch.has("type"))patch.put("type","task");if(!patch.has("body"))patch.put("body","");if(!patch.has("done"))patch.put("done",false)}}
   if(patch.has("title")){val title=patch.getString("title").trim();require(title.isNotEmpty()){ "请填写内容。" };patch.put("title",title)}
   if(patch.optJSONObject("schedule")!=null){require(TodoState.validSchedule(patch.getJSONObject("schedule"))){"日期或提醒时间无效。"};patch.put("done",false)}
   s.patch(id,kind,patch,actor)
  };return id
 }
 fun reorder(store:TodoStore,day:String,ids:List<String>,actor:Int=0,expected:Long?=null,alive:()->Boolean={true}){
  require(TodoState.validDay(day)&&ids.size in 1..1000&&ids.distinct().size==ids.size){"排序内容无效。"}
  store.commit(alive){s->
   check(expected==null||expected==store.revision){"列表已变化，请刷新后重试。"}
   check(ids.all{s.find(it)?.kind in setOf("item","routine")}){"列表已变化，请刷新后重试。"};s.patch("order_"+day.replace("-",""),"order",JSONObject().put("day",day).put("sequence",JSONArray(ids)),actor)}
 }
 /** Update only the date register. Keep notification time, peer time zone,
  * completion state, labels and attachments on the existing row. */
 internal fun reschedule(state:TodoState,id:String,day:String,expectedKey:String,actor:Int=0):Map<String,String> {
  require(day.isEmpty() || TodoState.validDay(day)) { "日期无效。" }
  val row=state.find(id)
  check(row!=null && row.kind=="item" && row.scheduleKey==expectedKey) {
   "事项或安排日期已变化，请刷新后重试。"
  }
  val original=row.obj("schedule")
  check(original==null || original.optString("repeat")=="once") {
   "请在原有重复安排中处理这项待办。"
  }
  val previous=original?.optString("day").orEmpty()
  if(day!=previous) {
   val schedule=if(day.isEmpty())JSONObject.NULL else {
    val next=if(original!=null)JSONObject(original.toString()) else JSONObject()
     .put("minute",-1).put("repeat","once").put("zone",java.time.ZoneId.systemDefault().id)
    next.put("day",day)
   }
   state.patch(id,"item",JSONObject().put("schedule",schedule),actor)
  }
  return mapOf("previousDay" to previous, "scheduleKey" to row.scheduleKey)
 }

 fun latest(row:TodoRow,now:Long):Long? {
  val once=row.obj("schedule")?.optString("repeat")=="once";var next=TodoState.next(row,if(once)0 else now-9L*86400000);var last:Long?=null
  repeat(12){val due=next?:return last;if(due>now)return last;last=due;next=TodoState.next(row,due)};return last
 }
 fun actionDue(row:TodoRow,now:Long)=latest(row,now)?:TodoState.next(row,now)
 fun dueOnDay(row:TodoRow,day:String):Long? {require(TodoState.validDay(day)){"日期无效。"};val zone=java.time.ZoneId.of(row.obj("schedule")!!.getString("zone"));val at=java.time.LocalDate.parse(day).atStartOfDay(zone).toInstant().toEpochMilli();return TodoState.next(row,at,true)?.takeIf{java.time.Instant.ofEpochMilli(it).atZone(zone).toLocalDate().toString()==day}}
 fun complete(store:TodoStore,id:String,done:Boolean,actor:Int=0,day:String=""){
  val row=store.snapshot().find(id)?:error("记录已移除。");require(row.kind=="item"){"此记录不能完成。"};val schedule=row.obj("schedule")
  if(done&&schedule!=null&&schedule.optString("repeat")!="once"&&schedule.getInt("minute")>=0){val due=(if(day.isNotEmpty())dueOnDay(row,day)else actionDue(row,System.currentTimeMillis()))?:error("这一天没有需要完成的提醒。");resolve(store,id,row.scheduleKey,due,"complete",0,actor);return}
  store.update{it.patch(id,"item",JSONObject().put("done",done),actor)}
 }
 fun resolve(store:TodoStore,id:String,scheduleKey:String,due:Long,action:String,until:Long,actor:Int=0){
  if(store.snapshot().find(id)?.kind=="routine"){TodoRoutines.resolveReminder(store,id,scheduleKey,due,action,until,actor);return}
  require(action in setOf("complete","dismiss","snooze")){"提醒操作无效。"};val now=System.currentTimeMillis();require(action!="snooze"||(until>now&&until<=now+7L*86400000)){"稍后提醒时间无效。"}
  store.update{s->val row=s.find(id)?:error("记录已移除。");require(row.scheduleKey==scheduleKey&&TodoState.next(row,due,true)==due){"提醒时间已变化，请刷新后重试。"}
   s.patch(TodoState.occurrenceId(row,due),"occurrence",JSONObject().put("parent",id).put("due",due).put("resolution",JSONObject().put("action",action).put("at",if(action=="snooze")until else now)),actor)
   if(action=="complete"&&row.obj("schedule")?.optString("repeat")=="once")s.patch(id,"item",JSONObject().put("done",true),actor)
  }
 }
 fun pending(state:TodoState,now:Long):List<JSONObject> = state.visible().filter{it.kind=="item"&&!it.flag("done")}.mapNotNull{row->
  val due=latest(row,now)?:return@mapNotNull null;val resolution=state.find(TodoState.occurrenceId(row,due))?.obj("resolution");val action=resolution?.optString("action");if(action in setOf("complete","dismiss"))return@mapNotNull null
  val at=if(action=="snooze")resolution!!.getLong("at")else due;if(at>now)return@mapNotNull null
  val zone = java.time.ZoneId.of(row.obj("schedule")!!.getString("zone"))
 val occurrence = java.time.Instant.ofEpochMilli(due).atZone(zone).toLocalDate()
 JSONObject().put("id",row.id).put("title",row.content).put("body","").put("due",due).put("at",at)
  .put("scheduleKey",row.scheduleKey).put("occurrenceDay",occurrence.toString())
 }.plus(TodoRoutines.pending(state,now)).sortedBy{it.getLong("at")}
 fun nextAlarm(state:TodoState,now:Long):Long? {
  var earliest:Long?=TodoRoutines.nextAlarm(state,now)
  state.visible().filter{it.kind=="item"&&!it.flag("done")}.forEach{row->
   val last=latest(row,now);if(last!=null){val r=state.find(TodoState.occurrenceId(row,last))?.obj("resolution");if(r?.optString("action")=="snooze"&&r.getLong("at")>now)earliest=minOf(earliest?:Long.MAX_VALUE,r.getLong("at"))}
   var next=TodoState.next(row,now);for(i in 0 until 32){val due=next?:break;val action=state.find(TodoState.occurrenceId(row,due))?.obj("resolution")?.optString("action");if(action in setOf("complete","dismiss")){next=TodoState.next(row,due);continue};earliest=minOf(earliest?:Long.MAX_VALUE,due);break}
  };return earliest
 }
}
