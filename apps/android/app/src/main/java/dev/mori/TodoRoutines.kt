package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.UUID

/** Dated immutable definitions preserve history; outcomes are keyed by series + day. */
internal object TodoRoutines {
 fun validDefinition(o:JSONObject?)=runCatching{
  o!=null&&(o.length()==5&&!o.has("checks")||o.length()==6&&TodoChecklist.validItems(o.opt("checks")))&&o.get("content") is String&&o.getString("content").length in 1..8448&&o.getString("content").isNotBlank()&&!o.getString("content").contains('\u0000')&&
   o.getJSONArray("days").let{a->a.length() in 1..7&&(0 until a.length()).all{a.get(it) is Number&&a.getDouble(it)==a.getInt(it).toDouble()&&a.getInt(it) in 1..7}&&(0 until a.length()).map{a.getInt(it)}.distinct().size==a.length()}&&
   o.get("minute") is Number&&o.getDouble("minute")==o.getInt("minute").toDouble()&&o.getInt("minute") in -1..1439&&o.get("enabled") is Boolean&&o.get("zone") is String&&o.getString("zone").length in 1..80&&ZoneId.of(o.getString("zone"))!=null
 }.getOrDefault(false)
 fun validResolution(o:JSONObject?)=runCatching{o!=null&&o.length()==2&&o.getString("action") in setOf("pending","complete","skip","dismiss","snooze")&&o.get("at") is Number&&o.getDouble("at")==o.getLong("at").toDouble()&&o.getLong("at") in 0..4102444800000L}.getOrDefault(false)
 fun key(rule:TodoRow)=rule.fields.getValue("definition").let{"${it.clock}-${it.actor}"}
 private val rank=compareBy<TodoRow>({it.fields.getValue("definition").clock},{it.fields.getValue("definition").actor},{it.id})
 fun ruleOn(state:TodoState,id:String,day:String)=state.visible().filter{it.kind=="routineRule"&&it.text("parent")==id&&it.text("day")<=day}.maxWithOrNull(rank)
 // Whole-day widgets resolve every routine against the same immutable store
 // snapshot. Use the exact ruleOn tie-breaker in one pass over the rules.
 internal fun rulesOn(rows:List<TodoRow>,day:String):Map<String,TodoRow>{
  val result=HashMap<String,TodoRow>()
  for(row in rows){
   if(row.deleted||row.kind!="routineRule"||row.text("day")>day)continue
   val parent=row.text("parent")
   val prior=result[parent]
   if(prior==null||rank.compare(row,prior)>0)result[parent]=row
  }
  return result
 }
 fun occurs(rule:TodoRow?,day:String):Boolean {
  val definition=rule?.obj("definition")?:return false
  if(!definition.getBoolean("enabled")||!TodoState.validDay(day))return false
  val weekday=LocalDate.parse(day).dayOfWeek.value;val days=definition.getJSONArray("days")
  return (0 until days.length()).any{days.getInt(it)==weekday}
 }
 fun dayId(id:String,day:String)="${id}_day_${day.replace("-","")}"
 private fun resolution(state:TodoState,id:String,day:String)=state.find(dayId(id,day))?.obj("resolution")
 private fun handled(value:JSONObject?)=value?.optString("action") in setOf("complete","skip","dismiss")
 fun query(state:TodoState):List<Map<String,Any?>> {
  val children=state.visible().filter{it.kind in setOf("routineRule","routineDay","routineCheck")}.groupBy{it.text("parent")}
  return state.visible().filter{it.kind=="routine"}.sortedBy{it.number("created")}.map{root->
   TodoStore.map(TodoDetails.addTo(root,JSONObject().put("id",root.id).put("created",root.number("created"))
    .put("rules",JSONArray().also{a->children[root.id].orEmpty().filter{it.kind=="routineRule"}.forEach{r->a.put(r.view().put("ruleKey",key(r)).put("clock",r.fields.getValue("definition").clock).put("actor",r.fields.getValue("definition").actor))}})
    .put("days",JSONArray().also{a->children[root.id].orEmpty().filter{it.kind=="routineDay"}.forEach{a.put(it.view().put("noteKey",TodoChecklist.noteKey(it)))}})
    .put("checks",JSONArray().also{a->children[root.id].orEmpty().filter{it.kind=="routineCheck"}.forEach{a.put(it.view())}})))
  }
 }
 fun save(store:TodoStore,args:JSONObject,actor:Int=0):String {
  val id=args.optString("id",UUID.randomUUID().toString().replace("-",""))
  store.update{state->applyRule(state,id,args,actor)}
  return id
 }
 /** Also used by the row's time picker under the attachment transaction. */
 internal fun applyRule(state:TodoState,id:String,args:JSONObject,actor:Int=0){
  val change=args.optString("changeId");val day=args.optString("day")
  val definition=args.optJSONObject("definition");val expected=args.optString("expectedKey")
  require(Regex("^[a-zA-Z0-9_-]{1,60}$").matches(id)&&Regex("^[a-f0-9]{32}$").matches(change)&&TodoState.validDay(day)&&validDefinition(definition)){"请填写内容、至少一个重复星期和有效日期。"}
  val ruleId="${id}_r_$change"
  val saved=state.find(ruleId)
   if(saved!=null){
    check(saved.kind=="routineRule"&&saved.text("parent")==id&&saved.text("day")==day&&sameDefinition(saved.obj("definition")!!,definition!!)){"保存请求已变化，请重新打开固定待办。"}
    return
   }
   val root=state.find(id);check(root==null||root.kind=="routine"){"记录类型已变化。"}
   val current=ruleOn(state,id,day);check((current?.let{key(it)}?:"")==expected){"固定待办已在另一端更新，请刷新后重试。"}
   if(args.has("expectedSchedule")){
   check(args.getString("expectedSchedule")==signature(state,id)){"后续安排已变化，请重新打开固定待办。"}
  }
  val existing=state.visible().firstOrNull{it.kind=="routineRule"&&it.text("parent")==id}
   check(existing==null||existing.obj("definition")!!.getString("zone")==definition!!.getString("zone")){"固定待办使用创建时的时区，请保留原时区。"}
   if(root==null)state.patch(id,"routine",JSONObject().put("created",System.currentTimeMillis()),actor)
   state.patch(ruleId,"routineRule",JSONObject().put("parent",id).put("day",day).put("definition",JSONObject(definition!!.toString())),actor)
 }
 private fun sameDefinition(a:JSONObject,b:JSONObject)=a.getString("content")==b.getString("content")&&a.getInt("minute")==b.getInt("minute")&&a.getString("zone")==b.getString("zone")&&a.getBoolean("enabled")==b.getBoolean("enabled")&&a.getJSONArray("days").toString()==b.getJSONArray("days").toString()&&a.optJSONArray("checks")?.toString()==b.optJSONArray("checks")?.toString()
 fun setDay(store:TodoStore,id:String,day:String,action:String,expected:String,actor:Int=0) {
  store.update{state->applyDay(state,id,day,action,expected,actor)}
 }
 internal fun applyDay(state:TodoState,id:String,day:String,action:String,expected:String,actor:Int=0){
  require(TodoState.validDay(day)&&action in setOf("pending","complete","skip")){"当天操作无效。"}
   check(state.find(id)?.kind=="routine"){"固定待办已移除。"}
   val rule=ruleOn(state,id,day);check(occurs(rule,day)&&key(rule!!)==expected){"当天安排已变化，请刷新后重试。"}
   check(action!="complete"||TodoChecklist.items(rule).isEmpty()){"请逐项勾选检查清单，全部勾完后自动完成。"}
   writeResolution(state,id,day,action,System.currentTimeMillis(),actor)
 }
 private fun writeResolution(state:TodoState,id:String,day:String,action:String,at:Long,actor:Int,reminderKey:String="",due:Long=0)=
  state.patch(dayId(id,day),"routineDay",JSONObject().put("parent",id).put("day",day).put("reminderKey",reminderKey).put("due",due).put("resolution",JSONObject().put("action",action).put("at",at)),actor)
 private fun isCurrentSnooze(outcome:TodoRow?,rule:TodoRow,due:Long)=outcome?.obj("resolution")?.optString("action")=="snooze"&&outcome.text("reminderKey")==key(rule)&&outcome.number("due")==due
 private fun alarmAt(state:TodoState,id:String,day:String,rule:TodoRow,due:Long):Long {
  val outcome=state.find(dayId(id,day));return if(isCurrentSnooze(outcome,rule,due))outcome!!.obj("resolution")!!.getLong("at")else due
 }
 fun contentOn(state:TodoState,id:String,day:String):String {
  require(TodoState.validDay(day)&&state.find(id)?.kind=="routine"){"固定待办日期无效。"}
  val rule=ruleOn(state,id,day);check(occurs(rule,day)){"这一天没有此固定待办。"}
  return rule!!.obj("definition")!!.getString("content")
 }
 private fun due(rule:TodoRow,day:String):Long? {
  val definition=rule.obj("definition")!!;if(!occurs(rule,day)||definition.getInt("minute")<0)return null
  val row=TodoRow("routine_alarm","item");row.fields["schedule"]=TodoField(1,0,JSONObject().put("day",day).put("minute",definition.getInt("minute")).put("repeat","once").put("zone",definition.getString("zone")))
  return TodoState.next(row,0)
 }
 // Used only to check the draft in this transaction. Nothing is stored
 // or added to the wire format, including the optional JNI outcome vector.
 internal fun signature(changes:List<TodoRow>)=changes.joinToString("|"){it.id+":"+it.text("day")+":"+key(it)}
 internal fun signature(state:TodoState,id:String)=signature(timeline(state,id).map{it.rule})
 data class Segment(val rule:TodoRow,val start:LocalDate,val end:LocalDate)
 private fun timeline(state:TodoState,id:String) = timeline(state.rows.filter{!it.deleted&&it.kind=="routineRule"&&it.text("parent")==id})
 fun timeline(rules:List<TodoRow>):List<Segment> {
  val changes=MoriRoutines.plan(rules,LocalDate.of(2000,1,1)).changes
  return changes.mapIndexed{i,rule->Segment(rule,LocalDate.parse(rule.text("day")),if(i+1<changes.size)LocalDate.parse(changes[i+1].text("day")).minusDays(1)else LocalDate.of(2099,12,31))}
 }
 private fun localDay(instant:Long,rule:TodoRow)=Instant.ofEpochMilli(instant).atZone(ZoneId.of(rule.obj("definition")!!.getString("zone"))).toLocalDate()
 fun resolveReminder(store:TodoStore,id:String,key:String,due:Long,action:String,until:Long,actor:Int=0) {
  val now=System.currentTimeMillis();require(action in setOf("complete","dismiss","snooze")&&due in 0..4102444800000L&&(action!="snooze"||(until>now&&until<=now+7L*86400000))){"提醒操作无效。"}
  store.update{state->
   check(state.find(id)?.kind=="routine"){"固定待办已移除。"}
   val rules=timeline(state,id);check(rules.isNotEmpty()){ "固定待办已变化。" }
   val day=localDay(due,rules.first().rule).toString();val rule=ruleOn(state,id,day);val current=ruleOn(state,id,localDay(now,rules.first().rule).toString())
   check(rule!=null&&TodoRoutines.key(rule)==key&&TodoRoutines.due(rule,day)==due&&current?.obj("definition")?.optBoolean("enabled")==true&&!TodoChecklist.handled(state,id,day,rule)){"提醒已处理或安排已变化，请刷新后重试。"}
   check(action!="complete"||TodoChecklist.items(rule).isEmpty()){"请打开待办逐项检查，全部勾完后自动完成。"}
   writeResolution(state,id,day,action,if(action=="snooze")until else now,actor,key,due)
  }
 }
 private data class Candidate(val rule:TodoRow,val day:String,val due:Long)
 fun pending(state:TodoState,now:Long):List<JSONObject> {
  val result=mutableListOf<JSONObject>()
  state.visible().filter{it.kind=="routine"}.forEach{root->
   val timeline=timeline(state,root.id);if(timeline.isEmpty())return@forEach
   val today=localDay(now,timeline.first().rule);val current=ruleOn(state,root.id,today.toString())
   if(current?.obj("definition")?.optBoolean("enabled")!=true)return@forEach
   var latest:Candidate?=null
   for(segment in timeline){
    val end=minOf(segment.end,today)
    for(i in 0 until 8){
     val date=end.minusDays(i.toLong());if(date<segment.start||date<today.minusDays(8))break
     val day=date.toString();val due=due(segment.rule,day)
     if(due!=null&&due<=now){if(latest==null||due>latest!!.due)latest=Candidate(segment.rule,day,due);break}
    }
   }
   val included=mutableSetOf<String>()
   fun add(rule:TodoRow,day:String,due:Long){
    if(day in included||TodoChecklist.handled(state,root.id,day,rule))return
    val at=alarmAt(state,root.id,day,rule,due);if(at>now)return;included.add(day)
    result.add(JSONObject().put("id",root.id).put("title",rule.obj("definition")!!.getString("content")).put("body","").put("checklist",TodoChecklist.items(rule).isNotEmpty()).put("day",day).put("due",due).put("at",at).put("scheduleKey",key(rule)))
   }
   latest?.let{add(it.rule,it.day,it.due)}
   state.visible().filter{it.kind=="routineDay"&&it.text("parent")==root.id}.forEach{outcome->
    val rule=ruleOn(state,root.id,outcome.text("day"));val due=rule?.let{due(it,outcome.text("day"))}
    if(rule!=null&&due!=null&&isCurrentSnooze(outcome,rule,due))add(rule,outcome.text("day"),due)
   }
  };return result
 }
 fun nextAlarm(state:TodoState,now:Long):Long? {
  var earliest:Long?=null
  state.visible().filter{it.kind=="routine"}.forEach{root->
   val timeline=timeline(state,root.id);if(timeline.isEmpty())return@forEach
   val today=localDay(now,timeline.first().rule)
   for(segment in timeline){
    val definition=segment.rule.obj("definition")!!
    if(!definition.getBoolean("enabled")||definition.getInt("minute")<0||segment.end<today)continue
    var date=maxOf(segment.start,today)
    while(date<=segment.end){
     val day=date.toString();val due=due(segment.rule,day)
     if(due!=null){
      val resolution=resolution(state,root.id,day)
      if(!TodoChecklist.handled(state,root.id,day,segment.rule)){
       val at=alarmAt(state,root.id,day,segment.rule,due)
       if(at>now){earliest=minOf(earliest?:Long.MAX_VALUE,at);break}
      }
     };date=date.plusDays(1)
    }
   }
   state.visible().filter{it.kind=="routineDay"&&it.text("parent")==root.id&&it.obj("resolution")?.optString("action")=="snooze"}.forEach{outcome->
    val at=outcome.obj("resolution")!!.getLong("at");val rule=ruleOn(state,root.id,outcome.text("day"));val current=ruleOn(state,root.id,today.toString())
    val due=rule?.let{due(it,outcome.text("day"))}
    if(at>now&&rule!=null&&!TodoChecklist.handled(state,root.id,outcome.text("day"),rule)&&due!=null&&isCurrentSnooze(outcome,rule,due)&&current?.obj("definition")?.optBoolean("enabled")==true)earliest=minOf(earliest?:Long.MAX_VALUE,at)
   }
  };return earliest
 }
}
