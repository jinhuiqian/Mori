package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneId

/** Only numeric rule metadata crosses JNI. Rules are immutable once published. */
internal object MoriRoutines {
    init { System.loadLibrary("mori_android") }
    private external fun timeline(data: LongArray, used: Int): Int

    data class Plan(
        val changes:List<TodoRow>,val current:TodoRow?,val occurs:Boolean,val next:LocalDate?
    ) {
        fun ruleOn(day:LocalDate):TodoRow? {
            val index=changes.binarySearchBy(day.toString()){it.text("day")}
            return changes.getOrNull(if(index>=0)index else -index-2)
        }
    }

    fun plan(rules:List<TodoRow>,day:LocalDate,skip:Boolean=false,resolved:LongArray=longArrayOf()):Plan{
        require(rules.size+resolved.size<=TodoState.MAX_ROWS)
        val ordered=rules.sortedBy{it.id}
        val data=LongArray(3+ordered.size*4+resolved.size)
        data[0]=day.toEpochDay()
        data[1]=if(skip)1 else 0
        data[2]=resolved.size.toLong()
        resolved.copyInto(data,3+ordered.size*4)
        ordered.forEachIndexed{i,r->
            val at=3+i*4
            val field=r.fields.getValue("definition")
            val d=field.value as JSONObject
            val days=d.getJSONArray("days")
            var mask=0L
            if(d.getBoolean("enabled")){
                for(j in 0 until days.length())mask=mask or (1L shl (days.getInt(j)-1))
            }
            data[at]=LocalDate.parse(r.text("day")).toEpochDay()
            data[at+1]=field.clock
            data[at+2]=field.actor.toLong()
            data[at+3]=mask
        }
        val n=timeline(data,data.size)
        check(n in 0..ordered.size)
        return Plan(List(n){ordered[data[3+it].toInt()]},ordered.getOrNull(data[0].toInt()),data[2]==1L,
            data[1].takeIf{it>=0}?.let{LocalDate.ofEpochDay(it)})
    }

    fun rows(state:TodoState,day:LocalDate):List<RoutineRow>{
        val visible=state.visible()
        val byId=visible.associateBy{it.id}
        val rules=visible.filter{it.kind=="routineRule"}.groupBy{it.text("parent")}
        val iso=day.toString()
        // An occurrence may be complete from its checklist alone. The
        // sparse set is normally empty and never crosses JNI as content.
        val outcomes=visible.asSequence().filter {
            (it.kind=="routineDay"||it.kind=="routineCheck") && it.text("day")>iso
        }.groupBy({it.text("parent")},{it.text("day")})
        return visible.asSequence().filter{it.kind=="routine"}.sortedBy{it.number("created")}.mapNotNull{root->
            val items=rules[root.id]?:return@mapNotNull null
            val first=plan(items,day,true)
            val shown=first.current?:first.changes.firstOrNull()?:return@mapNotNull null
            val outcome=byId[TodoRoutines.dayId(root.id,iso)]
            val action=outcome?.obj("resolution")?.optString("action").orEmpty()
            fun complete(rule:TodoRow,date:String,status:String):Boolean{
                val checks=TodoChecklist.items(rule)
                return if(checks.isEmpty())status=="complete" else checks.all{
                    byId[TodoChecklist.checkId(root.id,date,it.getString("id"))]?.flag("done")==true
                }
            }
            val skipped=first.occurs&&action=="skip"
            val done=first.occurs&&!skipped&&complete(shown,iso,action)
            val future=outcomes[root.id]
            val schedule=if(first.next!=null&&future!=null&&first.next.toString() in future){
                val resolved=future.distinct().sorted().mapNotNull resolvedDay@{ key ->
                    val date=LocalDate.parse(key)
                    val rule=first.ruleOn(date)?:return@resolvedDay null
                    val status=byId[TodoRoutines.dayId(root.id,key)]?.obj("resolution")?.optString("action").orEmpty()
                    if(status=="skip"||complete(rule,key,status))date.toEpochDay() else null
                }.toLongArray()
                if(resolved.isEmpty())first else plan(items,day,true,resolved)
            }else first
            RoutineRow(root.id,day,schedule,shown,skipped,done,
                outcome?.text("note").orEmpty(),TodoChecklist.noteKey(outcome),
                outcome?.fields?.get("resolution")?.let{it.clock to it.actor})
        }.toList()
    }
}

internal data class RoutineRow(
    val id:String,val day:LocalDate,val plan:MoriRoutines.Plan,val rule:TodoRow,
    val skipped:Boolean,val done:Boolean,val note:String,val noteKey:String,val outcome:Pair<Long,Int>?
){
    val definition get()=rule.obj("definition")!!
    val text get()=definition.getString("content")
    val key get()=TodoRoutines.key(rule)
    val enabled get()=definition.getBoolean("enabled")
    val effective get()=if(plan.current==null)LocalDate.parse(rule.text("day"))else day
    val future get()=plan.changes.dropWhile{it.text("day")<=effective.toString()}

    fun saveNote(store:TodoStore,value:String){
        TodoChecklist.command(store,JSONObject().put("id",id).put("day",day.toString()).put("ruleKey",key)
            .put("note",value).put("noteKey",noteKey).put("changeId",taskId()),"note")
    }
    fun setSkipped(store:TodoStore,skip:Boolean)=synchronized(store){
        val latest=store.snapshot().find(TodoRoutines.dayId(id,day.toString()))
        check(latest?.fields?.get("resolution")?.let{it.clock to it.actor}==outcome){"当天安排已变化，请刷新后重试。"}
        TodoRoutines.setDay(store,id,day.toString(),if(skip)"skip"else"pending",key)
    }
}

internal data class RoutineDraft(
    val source:RoutineRow?,
    val day:LocalDate,
    val text:String="",
    val weekdays:Set<Int> = setOf(day.dayOfWeek.value),
    val minute:Int=-1,
    val enabled:Boolean=true,
    val zone:String=ZoneId.systemDefault().id,
    val id:String=source?.id?:taskId(),
    val change:String=taskId()
){
    companion object{
        fun edit(item:RoutineRow,revision:TodoRow=item.rule):RoutineDraft{
            val d=checkNotNull(revision.obj("definition"))
            val days=d.getJSONArray("days")
            val at=if(revision.id==item.rule.id)item.effective else LocalDate.parse(revision.text("day"))
            return RoutineDraft(item,at,d.getString("content"),
                (0 until days.length()).mapTo(sortedSetOf()){days.getInt(it)},d.getInt("minute"),
                d.getBoolean("enabled"),d.getString("zone"))
        }
    }
    fun request():JSONObject{
        val current=source?.plan?.ruleOn(day)
        val rule=current?:source?.plan?.changes?.firstOrNull()
        val definition=JSONObject().put("content",text.trim()).put("minute",minute).put("zone",zone)
            .put("enabled",enabled).put("days",JSONArray(weekdays.sorted()))
        // Preserve stable checklist IDs and per-day marks when the rule is edited.
        rule?.obj("definition")?.optJSONArray("checks")?.let{definition.put("checks",it)}
        return JSONObject().put("id",id).put("day",day.toString()).put("expectedKey",current?.let(TodoRoutines::key).orEmpty())
            .put("changeId",change).put("definition",definition)
            .put("expectedSchedule",TodoRoutines.signature(source?.plan?.changes.orEmpty()))
    }
}
