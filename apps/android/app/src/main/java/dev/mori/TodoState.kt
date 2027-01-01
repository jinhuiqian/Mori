package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import java.time.*
import java.time.format.DateTimeFormatter

internal data class TodoField(val clock:Long,val actor:Int,val value:Any?) {
 fun json()=JSONObject().put("clock",clock).put("actor",actor).put("value",value?:JSONObject.NULL)
 fun copyValue()=TodoField(clock,actor,when(value){is JSONObject->JSONObject(value.toString());is JSONArray->JSONArray(value.toString());else->value})
}
internal data class TodoRow(val id:String,val kind:String,var deleted:Boolean=false,val fields:MutableMap<String,TodoField> = linkedMapOf(),val details:MutableMap<String,TodoField> = linkedMapOf()) {
 fun text(key:String)=fields[key]?.value as? String?:""
 val content get()=if(fields.containsKey("content"))text("content")else text("title")+if(text("body").isNotEmpty())"\n"+text("body")else ""
 fun number(key:String)=(fields[key]?.value as? Number)?.toLong()?:0L
 fun flag(key:String)=fields[key]?.value==true
 fun obj(key:String)=fields[key]?.value as? JSONObject
 // A tombstone without a local delete stamp is an observation from
 // Windows, never a request to delete that record again.
 var removedAt: Long? = null
 val scheduleKey get()=fields["schedule"]?.let{"${it.clock}-${it.actor}"}?:"0-0"
 fun copyRow()=TodoRow(id,kind,deleted,fields.mapValues{it.value.copyValue()}.toMutableMap(),details.mapValues{it.value.copyValue()}.toMutableMap()).also{it.removedAt=removedAt}
 fun json()=JSONObject().put("id",id).put("kind",kind).put("deleted",deleted).put("fields",JSONObject().also{o->fields.forEach{(k,v)->o.put(k,v.json())}}).also{row->
  removedAt?.let{row.put("removedAt",it)}
  if(details.isNotEmpty())row.put("details",JSONObject().also{o->details.forEach{(k,v)->o.put(k,v.json())}})
 }
 fun view()=TodoDetails.addTo(this,JSONObject().put("id",id).put("kind",kind).put("scheduleKey",scheduleKey).also{o->fields.forEach{(k,v)->o.put(k,v.value?:JSONObject.NULL)}})
 companion object {
  fun read(o:JSONObject):TodoRow {
   val r=TodoRow(o.getString("id"),o.getString("kind"),o.getBoolean("deleted"))
   if(o.has("removedAt"))r.removedAt=o.getLong("removedAt")
   fun readFields(source:JSONObject,target:MutableMap<String,TodoField>){source.keys().forEach{k->val f=source.getJSONObject(k);target[k]=TodoField(f.getLong("clock"),f.getInt("actor"),f.get("value").takeUnless{it===JSONObject.NULL})}}
   readFields(o.getJSONObject("fields"),r.fields)
   if(o.has("details"))readFields(o.getJSONObject("details"),r.details)
   return r
  }
 }
}
internal class TodoState(var clock:Long=0,val rows:MutableList<TodoRow> = mutableListOf(),val labelCatalog:MutableSet<String> = linkedSetOf()) {
 // Last complete desktop snapshot accepted on this phone. A missing
 // baseline is a first sync (or an upgrade from the original store).
 var desktopClock:Long?=null
 fun copy()=TodoState(clock,rows.map{it.copyRow()}.toMutableList(),labelCatalog.toMutableSet()).also{it.desktopClock=desktopClock}
 fun json()=JSONObject().put("version",1).put("clock",clock).put("rows",JSONArray().also{a->rows.forEach{a.put(it.json())}}).put("labelCatalog",JSONArray(labelCatalog)).also{o->desktopClock?.let{o.put("desktopClock",it)}}
 fun find(id:String)=rows.firstOrNull{it.id==id&&!it.deleted}
 fun live(row:TodoRow)=live(row,::find)
 private fun live(row:TodoRow,find:(String)->TodoRow?)=!row.deleted&&when(row.kind){
  "item","mark","order","routine"->true
  "routineRule","routineDay","routineCheck"->find(row.text("parent"))?.kind=="routine"
  "attachment"->TodoChecklist.attachmentParent(row.text("parent"),find)
  else->find(row.text("parent"))?.kind=="item"
 }
 fun visible():List<TodoRow>{
  val index by lazy(LazyThreadSafetyMode.NONE){rows.asSequence().filterNot{it.deleted}.associateBy{it.id}}
  return rows.filter{row->live(row){id->index[id]}}
 }
 fun patch(id:String,kind:String,patch:JSONObject,actor:Int) {
  require(identifier.matches(id)&&actor in 0..1){"记录标识无效。"}
  var row=rows.firstOrNull{it.id==id};check(row?.deleted!=true){"记录已被删除，请重新添加。"}
  if(row==null){row=TodoRow(id,kind);rows.add(row)}else check(row.kind==kind){"记录类型已变化。"}
  clock=Math.addExact(clock,1)
  patch.keys().forEach{k->val v=patch.get(k);val registers=if(TodoDetails.isField(k))row.details else row.fields;registers[k]=TodoField(clock,actor,when(v){JSONObject.NULL->null;is JSONObject->JSONObject(v.toString());is JSONArray->JSONArray(v.toString());else->v})}
  validate()
 }
 fun delete(id:String){
  check(find(id)!=null){"记录已移除。"}
  clock=Math.addExact(clock,1)
  rows.filter{it.id==id||it.text("parent")==id}.forEach{
   it.deleted=true; it.removedAt=clock; it.fields.clear(); it.details.clear()
  }
 }
 fun acceptDesktop(next:TodoState){
  // Only a reply which includes all our rows (including tombstones)
  // can replace the current snapshot. An empty or truncated PC is not a clear.
  next.validate()
  val ids=next.rows.mapTo(hashSetOf()){it.id}
  require(next.clock>=clock && rows.all{it.id in ids}){"incomplete_desktop"}
  require(next.rows.none{it.removedAt!=null}){"unexpected_delete_marker"}
  clock=next.clock
  desktopClock=next.clock
  rows.clear()
  rows.addAll(next.rows)
  rows.sortBy{it.id}
 }
 fun merge(incoming:TodoState)=MoriSync.merge(this,incoming)
 fun validate(){checkedJson()}
 fun checkedJson():String {
  require(desktopClock?.let{it in 0..clock}!=false){"todo_baseline"}
  require(clock in 0..9_000_000_000_000_000L&&rows.size<=MAX_ROWS&&rows.map{it.id}.distinct().size==rows.size){"todo_state"}
  require(labelCatalog.all(TodoDetails::validLabel)){"todo_labels"}
  rows.forEach{r->
   require(identifier.matches(r.id)&&r.kind in setOf("item","mark","attachment","occurrence","order","routine","routineRule","routineDay","routineCheck")&&r.fields.size<=12){"todo_row"}
   require(r.removedAt?.let{r.deleted&&it in 1..clock}!=false){"todo_deleted_clock"}
   if(r.deleted){require(r.fields.isEmpty()&&r.details.isEmpty()){ "todo_deleted" };return@forEach}
   require(r.details.isEmpty()||((r.kind=="item"||r.kind=="routine")&&r.details.size<=2&&r.details.all{(k,f)->f.clock in 1..clock&&f.actor in 0..1&&TodoDetails.valid(k,f.value)})){"todo_details"}
   r.fields.forEach{(k,f)->
    require(f.clock in 1..clock&&f.actor in 0..1){"todo_clock"};val v=f.value
    fun string(max:Int)=v is String&&v.length<=max&&!v.contains('\u0000')
    val valid=when(k){
     "title"->string(240);"body"->string(8192);"type"->v in setOf("task","note")
     "content"->string(8448)&&r.text(k).isNotEmpty()
     "sequence"->v is JSONArray&&v.length()<=1000&&(0 until v.length()).all{v.get(it) is String&&identifier.matches(v.getString(it))}&&(0 until v.length()).map{v.getString(it)}.distinct().size==v.length()
     "color"->v in setOf("lemon","blue","rose","green","gray")
     "day"->string(10)&&validDay(r.text(k));"parent"->string(100)&&identifier.matches(r.text(k))
     "name"->string(240)&&r.text(k).isNotEmpty();"sha"->string(64)&&shaPattern.matches(r.text(k))
     "size"->v is Number&&v.toDouble()==v.toLong().toDouble()&&v.toLong() in 0..FILE_LIMIT
     "created","due"->v is Number&&v.toDouble()==v.toLong().toDouble()&&v.toLong() in 0..4102444800000L
     "done"->v is Boolean;"schedule"->v==null||validSchedule(v as? JSONObject)
     "note"->r.kind=="routineDay"&&string(8448)
     "noteChange"->r.kind=="routineDay"&&string(32)&&Regex("^[a-f0-9]{32}$").matches(r.text(k))
     "item"->r.kind=="routineCheck"&&string(16)&&Regex("^[a-f0-9]{16}$").matches(r.text(k))
     "definition"->r.kind=="routineRule"&&TodoRoutines.validDefinition(v as? JSONObject)
     "reminderKey"->r.kind=="routineDay"&&string(40)
     "resolution"->if(r.kind=="routineDay")TodoRoutines.validResolution(v as? JSONObject)else validResolution(v as? JSONObject);else->false
    };require(valid){"todo_field_$k"}
   }
   when(r.kind){
    "item"->require(r.text("type") in setOf("task","note")&&r.text("title").isNotEmpty()){ "todo_item" }
    "mark"->require(validDay(r.text("day"))&&r.text("title").isNotEmpty()){ "todo_mark" }
    "order"->require(validDay(r.text("day"))&&r.id=="order_"+r.text("day").replace("-","")&&r.fields.containsKey("sequence")){"todo_order"}
    "attachment"->require(identifier.matches(r.text("parent"))&&r.fields.containsKey("size")&&r.text("name").isNotEmpty()&&shaPattern.matches(r.text("sha"))){ "todo_attachment" }
    "occurrence"->require(identifier.matches(r.text("parent"))&&r.fields.containsKey("due")&&r.fields.containsKey("resolution")){ "todo_occurrence" }
    "routine"->require(r.id.length<=60&&r.fields.containsKey("created")){"todo_routine"}
    "routineCheck"->require(Regex("^[a-f0-9]{16}$").matches(r.text("item"))&&identifier.matches(r.text("parent"))&&validDay(r.text("day"))&&r.fields.containsKey("done")&&r.id==TodoChecklist.checkId(r.text("parent"),r.text("day"),r.text("item"))){"todo_check"}
    "routineRule"->require(identifier.matches(r.text("parent"))&&validDay(r.text("day"))&&r.fields.containsKey("definition")){"todo_routine_rule"}
    "routineDay"->require(identifier.matches(r.text("parent"))&&validDay(r.text("day"))&&r.fields.containsKey("resolution")&&r.id==TodoRoutines.dayId(r.text("parent"),r.text("day"))){"todo_routine_resolution"}
   }
   require(r.json().toString().toByteArray(Charsets.UTF_8).size<=65536){"todo_row_size"}
  }
  val encoded=json().toString()
  require(encoded.toByteArray(Charsets.UTF_8).size<=MAX_BYTES){"todo_capacity"}
  return encoded
 }
 companion object {
  const val MAX_ROWS=20000;const val MAX_BYTES=24*1024*1024;const val FILE_LIMIT=1024L*1024*1024
  val identifier=Regex("^[a-zA-Z0-9_-]{1,100}$");val shaPattern=Regex("^[a-f0-9]{64}$")
  fun read(o:JSONObject):TodoState {
   require(o.getInt("version")==1);val a=o.getJSONArray("rows")
   val labels=o.optJSONArray("labelCatalog")
   return TodoState(o.getLong("clock"),(0 until a.length()).map{TodoRow.read(a.getJSONObject(it))}.toMutableList(),
    if(labels==null)linkedSetOf() else (0 until labels.length()).mapTo(linkedSetOf()){labels.get(it) as String})
    .also { state-> if(o.has("desktopClock"))state.desktopClock=o.getLong("desktopClock") }
  }
  fun validDay(s:String)=runCatching{s.length==10&&LocalDate.parse(s).year in 2000..2099}.getOrDefault(false)
  fun validSchedule(o:JSONObject?)=runCatching{o!=null&&o.length()==4&&validDay(o.getString("day"))&&o.getInt("minute") in -1..1439&&o.getString("repeat") in setOf("once","daily","weekdays","weekly")&&(o.getInt("minute")>=0||o.getString("repeat")=="once")&&o.getString("zone").length in 1..80&&ZoneId.of(o.getString("zone"))!=null}.getOrDefault(false)
  private fun validResolution(o:JSONObject?)=runCatching{o!=null&&o.length()==2&&o.getString("action") in setOf("complete","dismiss","snooze")&&o.getLong("at") in 0..4102444800000L}.getOrDefault(false)
  fun occurrenceId(row:TodoRow,due:Long)="${row.id}_${row.scheduleKey}_$due"
  fun next(row:TodoRow,after:Long,inclusive:Boolean=false):Long? {
   val s=row.obj("schedule")?:return null;if(row.flag("done")||s.getInt("minute")<0)return null
   val first=LocalDate.parse(s.getString("day"));val zone=ZoneId.of(s.getString("zone"));val repeat=s.getString("repeat");val minute=s.getInt("minute")
   var day=Instant.ofEpochMilli(after).atZone(zone).toLocalDate().coerceAtLeast(first);if(repeat=="once")day=first
   repeat(9){
    val chosen=(repeat!="weekdays"||day.dayOfWeek !in setOf(DayOfWeek.SATURDAY,DayOfWeek.SUNDAY))&&(repeat!="weekly"||day.dayOfWeek==first.dayOfWeek)
    if(chosen){var at=day.atTime(minute/60,minute%60);var offsets=zone.rules.getValidOffsets(at);var n=0
     while(offsets.isEmpty()&&n++<180){at=at.plusMinutes(1);offsets=zone.rules.getValidOffsets(at)}
     val utc=at.atOffset(offsets.maxBy{it.totalSeconds}).toInstant().toEpochMilli()
     if(utc>after||(inclusive&&utc==after))return utc
     if(repeat=="once")return null
    };day=day.plusDays(1)
   };return null
  }
 }
}
