package dev.mori

import org.junit.Assert.*
import org.junit.Test
import org.json.JSONObject
import org.json.JSONArray
import java.time.Instant
import java.time.LocalDate

class TodoStateTest {
 @Test fun deletedRowsCarryTheObservedBaseAndOnlyCompleteRepliesCanReplaceThem(){
  val phone=TodoState()
  val desktop=TodoState()
  desktop.patch("one","item",item("初稿"),1)
  phone.acceptDesktop(desktop.copy())
  phone.delete("one")
  val pending=TodoState.read(phone.checkedJson().let(::JSONObject))
  assertEquals(1L,pending.desktopClock)
  assertEquals(2L,pending.rows.single().removedAt)
  assertThrows(IllegalArgumentException::class.java){pending.acceptDesktop(TodoState(clock=3))}
  assertTrue(pending.rows.single().deleted)
  desktop.patch("one","item",JSONObject().put("content","电脑编辑"),1)
  pending.acceptDesktop(desktop)
  assertEquals("电脑编辑",pending.find("one")!!.content)
  assertNull(pending.rows.single().removedAt)
  assertEquals(desktop.clock,pending.desktopClock)
 }
 @Test fun unifiedContentAndOrderMergeIndependently(){
  val a=TodoState();a.patch("one","item",item("一"),0);a.patch("two","item",item("二"),0);a.patch("order_20261006","order",JSONObject().put("day","2026-10-06").put("sequence",JSONArray(listOf("one","two"))),0)
  val b=a.copy();a.patch("order_20261006","order",JSONObject().put("sequence",JSONArray(listOf("two","one"))),1);b.patch("one","item",JSONObject().put("content","手机统一内容\n完整保留"),0);val before=a.copy();a.merge(b);b.merge(before)
  assertEquals(a.json().toString(),b.json().toString());assertEquals("手机统一内容\n完整保留",a.find("one")!!.content);assertEquals("two",(a.find("order_20261006")!!.fields["sequence"]!!.value as JSONArray).getString(0))
  val isolated=a.copy();(isolated.find("order_20261006")!!.fields["sequence"]!!.value as JSONArray).put(0,"one");assertEquals("two",(a.find("order_20261006")!!.fields["sequence"]!!.value as JSONArray).getString(0))
  a.delete("one");b.merge(a);assertNull(b.find("one"));assertTrue(b.visible().any{it.kind=="order"})
 }
 private fun item(title:String)=JSONObject().put("title",title).put("body","正文").put("type","task").put("done",false).put("created",1000L)
 @Test fun offlineFieldsAndDeletion(){
  val a=TodoState();a.patch("a","item",item("原始"),0);val b=a.copy();a.patch("a","item",JSONObject().put("title","电脑标题"),1);b.patch("a","item",JSONObject().put("body","手机正文"),0);val before=a.copy();a.merge(b);b.merge(before)
  assertEquals("电脑标题",a.find("a")!!.text("title"));assertEquals("手机正文",a.find("a")!!.text("body"));assertEquals(a.json().toString(),b.json().toString())
  a.delete("a");b.patch("a","item",JSONObject().put("body","离线旧修改"),0);a.merge(b);b.merge(a);assertNull(a.find("a"));assertNull(b.find("a"))
 }
 @Test fun sameFieldHasStableWinner(){val a=TodoState();a.patch("a","item",item("原始"),0);val b=a.copy();a.patch("a","item",JSONObject().put("title","电脑"),1);b.patch("a","item",JSONObject().put("title","手机"),0);val before=a.copy();a.merge(b);b.merge(before);assertEquals("电脑",a.find("a")!!.text("title"));assertEquals("电脑",b.find("a")!!.text("title"))}
 @Test fun recurringCalendarAndDst(){
  fun at(v:String)=Instant.parse(v).toEpochMilli()
  val s=TodoState();val schedule=JSONObject().put("day","2026-10-09").put("minute",540).put("repeat","weekdays").put("zone","Asia/Shanghai");s.patch("r","item",item("提醒").put("schedule",schedule),0)
  assertEquals(at("2026-10-12T01:00:00Z"),TodoState.next(s.find("r")!!,at("2026-10-09T01:00:00Z")))
  schedule.put("repeat","weekly");s.patch("r","item",JSONObject().put("schedule",schedule),0);assertEquals(at("2026-10-16T01:00:00Z"),TodoState.next(s.find("r")!!,at("2026-10-09T01:00:00Z")))
  schedule.put("day","2026-03-08").put("minute",150).put("repeat","daily").put("zone","America/New_York");s.patch("r","item",JSONObject().put("schedule",schedule),0)
  assertEquals(at("2026-03-08T07:00:00Z"),TodoState.next(s.find("r")!!,at("2026-03-08T00:00:00Z")));assertEquals(at("2026-03-09T06:30:00Z"),TodoState.next(s.find("r")!!,at("2026-03-08T07:00:00Z")))
  schedule.put("day","2026-11-01").put("minute",90);s.patch("r","item",JSONObject().put("schedule",schedule),0);assertEquals(at("2026-11-01T05:30:00Z"),TodoState.next(s.find("r")!!,at("2026-11-01T00:00:00Z")))
 }
 @Test fun malformedScheduleAndOversizedNoteRejected(){
  assertFalse(TodoState.validSchedule(JSONObject().put("day","2026-02-30").put("minute",540).put("repeat","daily").put("zone","Asia/Shanghai")))
  val s=TodoState();assertThrows(IllegalArgumentException::class.java){s.patch("a","item",item("标题").put("body","a".repeat(8193)),0)}
 }
 @Test fun jsonRoundTripAndTombstoneAreStable(){val s=TodoState();s.patch("a","item",item("中文😀"),0);val restored=TodoState.read(JSONObject(s.json().toString()));restored.validate();assertEquals("中文😀",restored.find("a")!!.text("title"));s.delete("a");restored.merge(s);assertTrue(restored.rows.single().fields.isEmpty());assertTrue(restored.rows.single().deleted)}

 @Test fun standaloneLabelsSurviveReopenAndDeleteAtomically(){
  val state=TodoState()
  TodoDetails.createLabel(state,"  独立标签  ")
  val restored=TodoState.read(JSONObject(state.json().toString()))
  assertEquals(setOf("独立标签"),restored.labelCatalog)
  assertTrue(restored.rows.isEmpty())
  restored.patch("a","item",item("记录").put("labels",JSONArray(listOf("独立标签","旧标签"))),0)
  TodoDetails.rememberUsedLabels(restored)
  assertEquals(1,TodoDetails.deleteLabel(restored,"独立标签"))
  assertEquals(listOf("旧标签"),TodoDetails.labels(restored.find("a")!!))
  assertEquals(setOf("旧标签"),TodoState.read(restored.json()).labelCatalog)
 }

 @Test fun pendingViewPreservesOccurrenceDatesAndIncludesUndatedItems(){
  val state=TodoState()
  val today=LocalDate.of(2026,12,1)
  val start=today.minusDays(2)
  val schedule=JSONObject().put("day",start.toString()).put("minute",540).put("repeat","daily").put("zone","Asia/Shanghai")
  state.patch("repeat","item",item("重复待办").put("schedule",schedule),0)
  state.patch("undated","item",item("无日期"),0)
  fun all()=TodoPending.query(state,today,"all",0,1)
  fun entries()=(all()["entries"] as List<*>).map{it as Map<*,*>}
  assertEquals(2,all()["overdue"])
  assertEquals(listOf("today","overdue","overdue","future","undated"),entries().map{it["group"]})
  assertEquals(today.minusDays(1).toString(),entries()[1]["day"])
  assertEquals(start.toString(),entries()[2]["day"])
  assertEquals(today.plusDays(1).toString(),entries()[3]["day"])
  val patch=JSONObject().put("id","repeat").put("day",start.toString()).put("scheduleKey",state.find("repeat")!!.scheduleKey)
  TodoPending.complete(state,patch)
  assertEquals(1,all()["overdue"])
  assertEquals(1,all()["dueToday"])
  assertFalse(state.find("repeat")!!.flag("done"))
  patch.put("scheduleKey","stale")
  assertThrows(IllegalStateException::class.java){TodoPending.complete(state,patch)}
  state.patch("another","item",item("后补").put("schedule",schedule),0)
  state.patch("order_20261201","order",JSONObject().put("day",today.toString())
    .put("sequence",JSONArray(listOf("repeat","another"))),0)
  assertEquals(listOf("repeat","another"),entries().filter{it["group"]=="today"}.map{it["id"]})
 }
}
