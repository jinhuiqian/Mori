package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.time.Instant

class TodoRoutinesTest {
 @Test fun detailsAreOptionalOnTheWireAndMergeIndependently(){
  val s=TodoState()
  s.patch("item","item",JSONObject().put("title","问题").put("type","task").put("labels",JSONArray(listOf("工作"))).put("relatedPerson","张三"),1)
  val row=s.find("item")!!
  assertEquals("工作",row.view().getJSONArray("labels").getString(0))
  val legacy=s.json()
  legacy.getJSONArray("rows").getJSONObject(0).remove("details")
  val peer=TodoState.read(legacy)
  peer.patch("item","item",JSONObject().put("title","旧版改正文"),0)
  s.merge(peer)
  assertEquals("旧版改正文",s.find("item")!!.text("title"))
  assertEquals("张三",TodoState.read(s.json()).find("item")!!.view().getString("relatedPerson"))
  s.patch("item","item",JSONObject().put("relatedPerson",""),1)
  assertEquals("工作",s.find("item")!!.view().getJSONArray("labels").getString(0))
  s.delete("item")
  s.validate()
  assertFalse(s.rows.single().json().has("details"))
 }

 private fun at(value:String)=Instant.parse(value).toEpochMilli()
 private fun definition(content:String="检查林德三菱双防和包保",minute:Int=-1,days:List<Int> = listOf(6,7),enabled:Boolean=true,zone:String="Asia/Shanghai")=
  JSONObject().put("content",content).put("minute",minute).put("days",JSONArray(days)).put("zone",zone).put("enabled",enabled)
 private fun add(state:TodoState,day:String,definition:JSONObject):TodoRow {
  if(state.find("weekend")==null)state.patch("weekend","routine",JSONObject().put("created",1000L),1)
  val id="weekend_r_${state.clock}";state.patch(id,"routineRule",JSONObject().put("parent","weekend").put("day",day).put("definition",definition),1)
  return state.find(id)!!
 }
 private fun state(minute:Int=-1)=TodoState().also{add(it,"2026-10-12",definition(minute=minute))}
 private fun outcome(state:TodoState,day:String,action:String,actor:Int=1,at:Long=1000,key:String="",due:Long=0){
  state.patch(TodoRoutines.dayId("weekend",day),"routineDay",JSONObject().put("parent","weekend").put("day",day).put("reminderKey",key).put("due",due).put("resolution",JSONObject().put("action",action).put("at",at)),actor)
 }
 @Test fun untimedWeekendsHaveIndependentCalendarOccurrences(){
  val s=state();assertNull(TodoRoutines.ruleOn(s,"weekend","2026-10-11"))
  assertFalse(TodoRoutines.occurs(TodoRoutines.ruleOn(s,"weekend","2026-10-16"),"2026-10-16"))
  assertTrue(TodoRoutines.occurs(TodoRoutines.ruleOn(s,"weekend","2026-10-17"),"2026-10-17"))
  assertTrue(TodoRoutines.occurs(TodoRoutines.ruleOn(s,"weekend","2026-10-18"),"2026-10-18"))
  assertNull(TodoActions.nextAlarm(s,at("2026-10-17T00:00:00Z")));assertTrue(TodoActions.pending(s,at("2026-10-18T12:00:00Z")).isEmpty())
  outcome(s,"2026-10-17","complete");outcome(s,"2026-10-18","skip")
  assertEquals("complete",s.find(TodoRoutines.dayId("weekend","2026-10-17"))!!.obj("resolution")!!.getString("action"))
  assertNull(s.find(TodoRoutines.dayId("weekend","2026-10-24")))
  outcome(s,"2026-10-18","pending");assertEquals(2,s.visible().count{it.kind=="routineDay"})
 }
 @Test fun editsPreserveHistoryAndCanPauseThenResume(){
  val s=state();add(s,"2026-10-24",definition("新检查",days=listOf(6)))
  assertEquals("检查林德三菱双防和包保",TodoRoutines.contentOn(s,"weekend","2026-10-17"))
  assertEquals("新检查",TodoRoutines.contentOn(s,"weekend","2026-10-24"))
  assertFalse(TodoRoutines.occurs(TodoRoutines.ruleOn(s,"weekend","2026-10-25"),"2026-10-25"))
  add(s,"2026-10-31",definition("新检查",days=listOf(6),enabled=false));add(s,"2026-11-07",definition("恢复检查",days=listOf(6)))
  assertFalse(TodoRoutines.occurs(TodoRoutines.ruleOn(s,"weekend","2026-10-31"),"2026-10-31"))
  assertEquals("恢复检查",TodoRoutines.contentOn(s,"weekend","2026-11-07"))
  add(s,"2026-10-18",definition("重新安排"))
  assertEquals("重新安排",TodoRoutines.contentOn(s,"weekend","2026-11-07"))
  assertEquals("检查林德三菱双防和包保",TodoRoutines.contentOn(s,"weekend","2026-10-17"))
 }
 @Test fun offlineDayOutcomesConvergeAndRoundTrip(){
  val a=state();val b=a.copy();outcome(a,"2026-10-17","complete",1);outcome(b,"2026-10-18","skip",0)
  val prior=a.copy();a.merge(b);b.merge(prior);assertEquals(a.json().toString(),b.json().toString())
  val reopened=TodoState.read(JSONObject(a.json().toString()));reopened.validate();assertEquals(a.json().toString(),reopened.json().toString())
  assertEquals(2,reopened.visible().count{it.kind=="routineDay"})
  val stale=b.copy();a.delete("weekend");a.merge(stale);assertFalse(a.visible().any{it.kind.startsWith("routine")})
 }
 @Test fun optionalAlarmAndSkipUseTheSelectedDate(){
  val s=state(540);val friday=at("2026-10-16T00:00:00Z")
  assertEquals(at("2026-10-17T01:00:00Z"),TodoActions.nextAlarm(s,friday))
  outcome(s,"2026-10-17","skip");assertEquals(at("2026-10-18T01:00:00Z"),TodoActions.nextAlarm(s,friday))
  assertTrue(TodoActions.pending(s,at("2026-10-17T01:01:00Z")).isEmpty())
  outcome(s,"2026-10-17","pending");assertEquals("检查林德三菱双防和包保",TodoActions.pending(s,at("2026-10-17T01:01:00Z")).single().getString("title"))
 }
 @Test fun snoozeSurvivesNextOccurrenceButNotRescheduling(){
  val s=state(540);val rule=TodoRoutines.ruleOn(s,"weekend","2026-10-17")!!
  outcome(s,"2026-10-17","snooze",at=at("2026-10-18T02:00:00Z"),key=TodoRoutines.key(rule),due=at("2026-10-17T01:00:00Z"))
  assertEquals(2,TodoActions.pending(s,at("2026-10-18T02:01:00Z")).size)
  add(s,"2026-10-17",definition(minute=600))
  assertEquals(at("2026-10-17T02:00:00Z"),TodoActions.nextAlarm(s,at("2026-10-17T00:00:00Z")))
 }
 @Test fun futureStartAndDstGapRemainSchedulable(){
  val s=TodoState();add(s,"2028-01-01",definition(minute=540))
  assertEquals(at("2028-01-01T01:00:00Z"),TodoActions.nextAlarm(s,at("2026-10-12T00:00:00Z")))
  val dst=TodoState();add(dst,"2026-03-01",definition(minute=150,days=listOf(7),zone="America/New_York"))
  assertEquals(at("2026-03-08T07:00:00Z"),TodoActions.nextAlarm(dst,at("2026-03-08T00:00:00Z")))
 }
 @Test fun malformedRulesCannotEnterSyncedState(){
  assertFalse(TodoRoutines.validDefinition(definition(days=emptyList())))
  assertFalse(TodoRoutines.validDefinition(definition(days=listOf(6,6))))
  assertFalse(TodoRoutines.validDefinition(definition(" ")))
  assertFalse(TodoRoutines.validDefinition(definition(minute=1440)))
  assertFalse(TodoRoutines.validDefinition(definition().put("enabled","true")))
  assertFalse(TodoRoutines.validDefinition(definition().put("days",JSONArray().put(6.5))))
 }
}
