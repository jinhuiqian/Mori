package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.time.Instant
import java.time.ZoneId

class TodayTodoTest {
 private val day="2026-10-26"
 private val zone=ZoneId.of("Asia/Shanghai")
 private fun schedule(date:String=day,minute:Int=-1,repeat:String="once",tz:String=zone.id)=JSONObject().put("day",date).put("minute",minute).put("repeat",repeat).put("zone",tz)
 private fun add(s:TodoState,id:String,scheduled:JSONObject?=schedule(),type:String="task",done:Boolean=false,created:Long=1){s.patch(id,"item",JSONObject().put("title",id).put("type",type).put("created",created).put("done",done).apply{if(scheduled!=null)put("schedule",scheduled)},0)}
 private fun routine(s:TodoState,checks:Boolean=true){
  s.patch("r","routine",JSONObject().put("created",5),0)
  s.patch("rule","routineRule",JSONObject().put("parent","r").put("day",day).put("definition",JSONObject().put("content","出门检查").put("days",JSONArray(listOf(1))).put("enabled",true).put("minute",540).put("zone",zone.id).apply{if(checks)put("checks",JSONArray().put(JSONObject().put("id","aaaaaaaaaaaaaaaa").put("content","钥匙")).put(JSONObject().put("id","bbbbbbbbbbbbbbbb").put("content","手机")))}),0)
 }
 private fun projection(s:TodoState)=TodayTodo.project(s,day,zone=zone)
 @Test fun onlyExplicitLocalTodayAndCompletedStayInDailyOrder(){
  val s=TodoState();add(s,"undated",null);add(s,"yesterday",schedule("2026-10-25"));add(s,"tomorrow",schedule("2026-10-27"));add(s,"b",created=2);add(s,"a",done=true);add(s,"note",type="note",created=3)
  s.patch("order_20261026","order",JSONObject().put("day",day).put("sequence",JSONArray(listOf("b","a"))),0)
  val p=projection(s);assertEquals(listOf("b","a","note"),p.entries.map{it.id});assertEquals(3,p.total);assertEquals(1,p.completed);assertFalse(p.entries.last().canToggle)
  TodayTodo.apply(s,day,"item:b",true,zone);assertEquals(listOf("b","a","note"),projection(s).entries.map{it.id})
 }
 @Test fun timedSchedulesUseLocalTodayAcrossZonesAndRetainCompleted(){
  val s=TodoState();add(s,"localToday",schedule("2026-10-25",20*60,"once","America/Los_Angeles"),done=true);add(s,"localTomorrow",schedule(day,20*60,"once","America/Los_Angeles"))
  assertEquals(listOf("localToday"),projection(s).entries.map{it.id});assertTrue(projection(s).entries.single().done)
 }
 @Test fun checklistIsExpandedAndCannotBeCompletedThroughItsParent(){
  val s=TodoState();routine(s);val p=projection(s)
  assertEquals(listOf("routine","check","check"),p.entries.map{it.kind});assertFalse(p.entries.first().canToggle);assertEquals(listOf(0,1,1),p.entries.map{it.depth})
  assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,"routine:r",true,zone)}
  TodayTodo.apply(s,day,"check:r:aaaaaaaaaaaaaaaa",true,zone);val clock=s.clock
  assertFalse(TodayTodo.apply(s,day,"check:r:aaaaaaaaaaaaaaaa",true,zone));assertEquals(clock,s.clock)
  TodayTodo.apply(s,day,"check:r:bbbbbbbbbbbbbbbb",true,zone);assertEquals(1,projection(s).completed);assertTrue(projection(s).entries.all{it.done});assertEquals(2,projection(s).entries.first().checksDone)
  TodayTodo.apply(s,day,"check:r:aaaaaaaaaaaaaaaa",false,zone);assertEquals(0,projection(s).completed);s.validate()
 }
 @Test fun skippedChecklistStaysVisibleAndCannotReplayChecks(){
  val s=TodoState();routine(s);s.patch(TodoRoutines.dayId("r",day),"routineDay",JSONObject().put("parent","r").put("day",day).put("resolution",JSONObject().put("action","skip").put("at",1)),0)
  assertEquals(3,projection(s).entries.size);assertTrue(projection(s).entries.first().skipped);assertTrue(projection(s).entries.none{it.canToggle})
  assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,"check:r:aaaaaaaaaaaaaaaa",true,zone)}
 }
 @Test fun recurringUndoUsesExistingResolutionAndHasNoTombstones(){
  val s=TodoState();add(s,"daily",schedule("2026-10-01",9*60,"daily"));val key="item:daily"
  TodayTodo.apply(s,day,key,true,zone);assertTrue(projection(s).entries.single().done)
  val clock=s.clock;assertFalse(TodayTodo.apply(s,day,key,true,zone));assertEquals(clock,s.clock)
  TodayTodo.apply(s,day,key,false,zone);assertFalse(projection(s).entries.single().done)
  val occurrence=s.visible().single{it.kind=="occurrence"};assertEquals("snooze",occurrence.obj("resolution")!!.getString("action"));assertEquals(occurrence.number("due"),occurrence.obj("resolution")!!.getLong("at"));assertTrue(s.rows.none{it.deleted});s.validate()
  TodayTodo.apply(s,day,key,true,zone);assertEquals(1,s.visible().count{it.kind=="occurrence"});assertTrue(projection(s).entries.single().done);s.validate()
 }
 @Test fun singleRoutineDesiredStateIsIdempotentAndReversible(){val s=TodoState();routine(s,false);TodayTodo.apply(s,day,"routine:r",true,zone);val clock=s.clock;assertFalse(TodayTodo.apply(s,day,"routine:r",true,zone));assertEquals(clock,s.clock);TodayTodo.apply(s,day,"routine:r",false,zone);assertEquals("pending",s.find(TodoRoutines.dayId("r",day))!!.obj("resolution")!!.getString("action"));s.validate()}
 @Test fun rapidIndependentChecksKeepTheirOwnVersionButOwnReplayAndRuleChangesFail(){
  val s=TodoState();routine(s);val a=projection(s).entries[1];val b=projection(s).entries[2]
  TodayTodo.apply(s,day,a.key,true,zone,expectedVersion=a.version)
  assertEquals(b.version,projection(s).entries[2].version);TodayTodo.apply(s,day,b.key,true,zone,expectedVersion=b.version)
  assertEquals(1,projection(s).completed)
  assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,a.key,true,zone,expectedVersion=a.version)}
  val before=projection(s).entries[2];val definition=JSONObject(s.find("rule")!!.obj("definition")!!.toString()).put("content","更新检查")
  s.patch("new_rule","routineRule",JSONObject().put("parent","r").put("day",day).put("definition",definition),1)
  assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,b.key,false,zone,expectedVersion=before.version)}
 }
 @Test fun undoOneOffAlarmRestoresExistingOccurrenceWithoutDeletion(){
  val s=TodoState();add(s,"alarm",schedule(minute=540),done=true);val row=s.find("alarm")!!;val due=projection(s).entries.single().due!!
  s.patch(TodoState.occurrenceId(row,due),"occurrence",JSONObject().put("parent",row.id).put("due",due).put("resolution",JSONObject().put("action","complete").put("at",due)),0)
  TodayTodo.apply(s,day,"item:alarm",false,zone);assertFalse(projection(s).entries.single().done);assertEquals("snooze",s.find(TodoState.occurrenceId(row,due))!!.obj("resolution")!!.getString("action"));assertTrue(s.rows.none{it.deleted});s.validate()
 }
 @Test fun legacyGlobalDoneRepeatingItemOnlyAppearsOnItsFirstDay(){val s=TodoState();add(s,"old",schedule("2026-10-01",540,"daily"),done=true);assertTrue(projection(s).entries.isEmpty());val first=TodayTodo.project(s,"2026-10-01",zone=zone);assertTrue(first.entries.single().done);TodayTodo.apply(s,"2026-10-01","item:old",false,zone);assertFalse(s.find("old")!!.flag("done"));s.validate()}
 @Test fun noteAndRemovedOrRescheduledItemsRejectActions(){val s=TodoState();add(s,"note",type="note");assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,"item:note",true,zone)};add(s,"task");s.patch("task","item",JSONObject().put("schedule",schedule("2026-10-27")),0);assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,"item:task",true,zone)};s.delete("task");assertThrows(IllegalStateException::class.java){TodayTodo.apply(s,day,"item:task",true,zone)}}
 @Test fun staleWidgetInstancePeerDayRevisionGenerationNonceAndLockAreRejected(){
  fun valid(widget:Int=1,active:Set<Int> = setOf(1),nonce:String="nonce",peer:String="peer",date:String=day,revision:Long=9,generation:Long=2,locked:Boolean=false)=TodayTodo.accepts(widget,active,nonce,"nonce",peer,"peer",date,day,revision,9,generation,2,locked)
  assertTrue(valid());assertFalse(valid(widget=2));assertFalse(valid(active=emptySet()));assertFalse(valid(nonce=""));assertFalse(valid(nonce="old"));assertFalse(valid(peer="old"));assertFalse(valid(date="2026-10-25"));assertFalse(valid(revision=8));assertFalse(valid(generation=1));assertFalse(valid(locked=true))
 }
 @Test fun countsVersionsAndTargetedActionsUseTheSameWinningRule(){
  val s=TodoState();routine(s);add(s,"note",type="note",done=true);add(s,"unplanned",null)
  val first=s.find("rule")!!
  s.patch("nextRule","routineRule",JSONObject().put("parent","r").put("day","2026-10-27")
      .put("definition",JSONObject(first.obj("definition").toString()).put("enabled",false)),1)
  TodayTodo.apply(s,day,"check:r:aaaaaaaaaaaaaaaa",true,zone)
  val p=projection(s)
  val counts=MoriToday.summary(s,day,s.clock,zone)
  assertEquals(2,p.total);assertEquals(1,p.completed)
  assertEquals(p.total,counts.total);assertEquals(p.completed,counts.completed)
  for(row in p.entries)assertEquals(row,MoriToday.entry(s,day,row.key,zone))
  assertNull(MoriToday.entry(s,day,"check:r:aaaaaaaaaaaaaaaa:invalid",zone))
  assertNull(MoriToday.entry(s,day,"item:unplanned",zone))
  assertEquals(0,MoriToday.summary(s,"2026-10-27",s.clock,zone).total)
 }
 @Test fun dayUsesTheLocalZoneAtMidnight(){val now=Instant.parse("2026-10-25T16:00:00Z").toEpochMilli();assertEquals(day,TodayTodo.today(now,zone));assertEquals("2026-10-25",TodayTodo.today(now,ZoneId.of("UTC")))}
 @Test fun collectionIdsSurviveCompletionAndReorderButSeparateDaysParentsAndChecks(){
  val s=TodoState();add(s,"task");routine(s)
  fun ids()=projection(s).entries.associate{it.key to TodayTodo.stableId(day,it.key)}
  val before=ids();assertEquals(4,before.values.toSet().size);assertTrue(before.values.all{it>=0})
  TodayTodo.apply(s,day,"item:task",true,zone);TodayTodo.apply(s,day,"check:r:aaaaaaaaaaaaaaaa",true,zone)
  s.patch("order_20261026","order",JSONObject().put("day",day).put("sequence",JSONArray(listOf("r","task"))),0)
  assertEquals(listOf("routine:r","check:r:aaaaaaaaaaaaaaaa","check:r:bbbbbbbbbbbbbbbb","item:task"),projection(s).entries.map{it.key})
  assertEquals(before,ids())
  before.forEach{(key,id)->assertNotEquals(id,TodayTodo.stableId("2026-10-27",key))}
  assertNotEquals(before.getValue("check:r:aaaaaaaaaaaaaaaa"),TodayTodo.stableId(day,"check:other:aaaaaaaaaaaaaaaa"))
 }
}
