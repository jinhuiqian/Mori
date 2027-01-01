package dev.mori
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.time.Instant

class TodoChecklistTest {
 private val day="2026-10-17"
 private fun state()=TodoState().also{s->
  s.patch("r","routine",JSONObject().put("created",1),1)
  s.patch("rule","routineRule",JSONObject().put("parent","r").put("day",day).put("definition",JSONObject().put("content","周末检查").put("days",JSONArray(listOf(6,7))).put("minute",540).put("zone","Asia/Shanghai").put("enabled",true).put("checks",JSONArray().put(JSONObject().put("id","aaaaaaaaaaaaaaaa").put("content","双防")).put(JSONObject().put("id","bbbbbbbbbbbbbbbb").put("content","包保")))),1)
 }
 private fun args(item:String="aaaaaaaaaaaaaaaa",done:Boolean=true)=JSONObject().put("id","r").put("day",day).put("ruleKey","2-1").put("item",item).put("done",done)
 @Test fun offlineChecksMergeAndEachDateIsIndependent(){
  val a=state();val b=a.copy();TodoChecklist.apply(a,args(),"check",1);TodoChecklist.apply(b,args("bbbbbbbbbbbbbbbb"),"check",0)
  assertFalse(TodoChecklist.done(a,"r",day,a.find("rule")));val before=a.copy();a.merge(b);b.merge(before);assertEquals(a.json().toString(),b.json().toString())
  assertTrue(TodoChecklist.done(a,"r",day,a.find("rule")));assertFalse(TodoChecklist.done(a,"r","2026-10-18",a.find("rule")))
  assertTrue(TodoActions.pending(a,Instant.parse("2026-10-17T01:01:00Z").toEpochMilli()).isEmpty())
  TodoChecklist.apply(a,args(done=false),"check");assertTrue(TodoActions.pending(a,Instant.parse("2026-10-17T01:01:00Z").toEpochMilli()).single().getBoolean("checklist"))
  val reopened=TodoState.read(JSONObject(a.json().toString()));reopened.validate();assertEquals(a.json().toString(),reopened.json().toString())
 }
 @Test fun notesHaveIndependentClockAndConflictProtection(){
  val s=state();val note=args().put("note","现场正常").put("noteKey","").put("changeId","a".repeat(32));TodoChecklist.apply(s,note,"note");val clock=s.clock;TodoChecklist.apply(s,note,"note");assertEquals(clock,s.clock)
  TodoChecklist.apply(s,args(),"check");assertEquals("现场正常",s.find(TodoRoutines.dayId("r",day))!!.text("note"))
  assertThrows(IllegalStateException::class.java){TodoChecklist.apply(s,JSONObject(note.toString()).put("note","旧稿").put("changeId","b".repeat(32)),"note")}
  assertTrue(TodoChecklist.needsSchema3(s));assertTrue(TodoChecklist.attachmentParent(s,TodoRoutines.dayId("r",day)));s.delete("r");assertFalse(TodoChecklist.attachmentParent(s,TodoRoutines.dayId("r",day)))
 }
 @Test fun validatorsRejectDuplicateItemsAndStaleChecks(){
  val s=state();val d=s.find("rule")!!.obj("definition")!!;d.getJSONArray("checks").put(d.getJSONArray("checks").getJSONObject(0));assertFalse(TodoRoutines.validDefinition(d))
  assertThrows(IllegalStateException::class.java){TodoChecklist.apply(state(),args().put("ruleKey","old"),"check")}
  assertThrows(IllegalStateException::class.java){TodoChecklist.apply(state(),args("cccccccccccccccc"),"check")}
 }
}
