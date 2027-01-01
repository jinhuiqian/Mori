package dev.mori

import org.json.JSONArray
import org.json.JSONObject

internal object TodoChecklist {
 fun items(rule:TodoRow?):List<JSONObject> = rule?.obj("definition")?.optJSONArray("checks")?.let{a->(0 until a.length()).map{a.getJSONObject(it)}}?:emptyList()
 fun validItems(value:Any?)=runCatching{value is JSONArray&&value.length()<=50&&(0 until value.length()).all{val o=value.getJSONObject(it);o.length()==2&&o.get("id") is String&&Regex("^[a-f0-9]{16}$").matches(o.getString("id"))&&o.get("content") is String&&o.getString("content").length in 1..240&&o.getString("content").isNotBlank()&&!o.getString("content").contains('\u0000')}&&(0 until value.length()).map{value.getJSONObject(it).getString("id")}.distinct().size==value.length()}.getOrDefault(false)
 fun checkId(id:String,day:String,item:String)="${id}_c_${day.replace("-","")}_$item"
 fun done(state:TodoState,id:String,day:String,rule:TodoRow?):Boolean {val items=items(rule);return items.isNotEmpty()&&items.all{state.find(checkId(id,day,it.getString("id")))?.flag("done")==true}}
 fun handled(state:TodoState,id:String,day:String,rule:TodoRow?):Boolean {
  val action=state.find(TodoRoutines.dayId(id,day))?.obj("resolution")?.optString("action")
  return action in setOf("skip","dismiss")||if(items(rule).isNotEmpty())done(state,id,day,rule)else action=="complete"
 }
 fun guard(state:TodoState,id:String,day:String,key:String):TodoRow {
  require(TodoState.validDay(day)&&state.find(id)?.kind=="routine"){"固定待办已移除或日期无效。"}
  val rule=TodoRoutines.ruleOn(state,id,day);check(TodoRoutines.occurs(rule,day)&&TodoRoutines.key(rule!!)==key){"当天安排已变化，请刷新后重试。"};return rule!!
 }
 fun ensureDay(state:TodoState,id:String,day:String,actor:Int) {
  if(state.find(TodoRoutines.dayId(id,day))==null)state.patch(TodoRoutines.dayId(id,day),"routineDay",JSONObject().put("parent",id).put("day",day).put("resolution",JSONObject().put("action","pending").put("at",0)),actor)
 }
 fun noteKey(row:TodoRow?)=row?.fields?.get("note")?.let{"${it.clock}-${it.actor}"}?:""
 fun command(store:TodoStore,args:JSONObject,method:String,actor:Int=0)=store.update{apply(it,args,method,actor)}
 fun apply(state:TodoState,args:JSONObject,method:String,actor:Int=0) {
  val id=args.optString("id");val day=args.optString("day");val rule=guard(state,id,day,args.optString("ruleKey"));val outcome=state.find(TodoRoutines.dayId(id,day))
  when(method){
   "check"->{
    val item=args.optString("item");check(items(rule).any{it.getString("id")==item}&&outcome?.obj("resolution")?.optString("action")!="skip"){"检查项已变化或当天已跳过，请刷新或恢复当天。"}
    state.patch(checkId(id,day,item),"routineCheck",JSONObject().put("parent",id).put("day",day).put("item",item).put("done",args.optBoolean("done")),actor)
   }
   "note"->{
    val note=args.optString("note");val change=args.optString("changeId");require(note.length<=8448&&!note.contains('\u0000')&&Regex("^[a-f0-9]{32}$").matches(change)){"备注最多 8448 个字符。"}
    if(outcome?.text("noteChange")==change&&outcome.text("note")==note)return
    check(noteKey(outcome)==args.optString("noteKey")){"当天备注已在另一端更新，草稿已保留，请刷新后合并内容。"}
    ensureDay(state,id,day,actor);state.patch(TodoRoutines.dayId(id,day),"routineDay",JSONObject().put("note",note).put("noteChange",change),actor)
   }
   else->ensureDay(state,id,day,actor)
  }
 }
 fun attachmentParent(state:TodoState,id:String)=attachmentParent(id,state::find)
 fun attachmentParent(id:String,find:(String)->TodoRow?):Boolean {
  val parent=find(id)
  return parent?.kind=="item"||parent?.kind=="routineDay"&&find(parent.text("parent"))?.kind=="routine"
 }
 fun needsSchema3(state:TodoState)=state.rows.any{it.kind=="attachment"&&state.find(it.text("parent"))?.kind=="routineDay"||it.kind=="routineCheck"||it.fields.containsKey("note")||it.obj("definition")?.has("checks")==true}
}
