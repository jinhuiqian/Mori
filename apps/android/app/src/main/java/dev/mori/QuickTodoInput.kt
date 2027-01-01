package dev.mori

import org.json.JSONObject
import java.time.LocalDate
import java.time.LocalDateTime

/** Only the in-process composer holds a clock anchor and dismissed date.
 * No draft, parser handle or timing state is placed in a Bundle. */
internal class QuickTodoInput {
    private var state=""
    data class Match(val body:String,val date:LocalDate,val minute:Int,val badge:String,val labels:List<String>,val person:String){
        fun apply(draft:TaskDraft):TaskDraft=draft.copy(text=body,day=date,minute=minute,person=person).withLabels(labels)
    }

    fun update(raw:String,day:LocalDate,dismiss:Boolean=false,now:LocalDateTime=LocalDateTime.now(),
               labels:List<String> = emptyList(),person:String=""):Match?{
        if(raw.isBlank()){state="";return null}
        val input=if(labels.isEmpty()&&person.isEmpty())state else {
            val options=if(state.isEmpty())JSONObject()else JSONObject(state)
            options.put("labels",org.json.JSONArray(labels)).put("person",person).toString()
        }
        val json=MoriEditor.schedule(raw,day.toEpochDay().toInt(),now.toLocalDate().toEpochDay().toInt(),
            now.hour*60+now.minute,input,if(dismiss)1 else 0)
        if(json==null){state="";return null}
        val v=JSONObject(json)
        val labels=v.getJSONArray("labels")
        val result=Match(v.getString("content"),LocalDate.parse(v.getString("day")),v.getInt("minute"),
            v.getString("badge"),List(labels.length()){labels.getString(it)},v.getString("person"))
        state=v.getJSONObject("state").toString()
        return result
    }
}
