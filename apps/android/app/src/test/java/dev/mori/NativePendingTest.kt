package dev.mori

import java.time.LocalDate
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class NativePendingTest {
    private val start = LocalDate.of(2000,1,1)
    private fun task(date: LocalDate?, repeat: String = "daily"): JSONObject {
        val item = JSONObject().put("title","示例").put("type","task")
        if (date != null) item.put("schedule",JSONObject()
            .put("day",date.toString()).put("minute",540).put("repeat",repeat).put("zone","Asia/Shanghai"))
        return item
    }
    @Suppress("UNCHECKED_CAST")
    private fun entries(page: Map<String,Any>) = page.getValue("entries") as List<Map<String,Any>>

    @Test fun timeSuggestionsKeepTheTaskDayAndTimeZone(){
        val utc=java.time.ZonedDateTime.parse("2026-12-15T15:48:20Z")
        val today=TaskDraft.fresh(utc.toLocalDate()).copy(zone="Asia/Shanghai")
        assertEquals(1439,today.initialReminder(utc))
        assertEquals(10*60+15,today.initialReminder(utc.withHour(2).withMinute(0)))
        assertEquals(540,today.copy(day=utc.toLocalDate().plusDays(1)).initialReminder(utc))
        assertEquals(0,today.copy(minute=0).initialReminder(utc))
    }

    @Test fun deepPageEndsOnTheOriginalOccurrenceAndKeepsTheUndatedTail() {
        val state = TodoState()
        state.patch("repeat","item",task(start),1)
        state.patch("undated","item",task(null),0)
        val end = LocalDate.of(2099,12,31)
        val overdue = (end.toEpochDay()-start.toEpochDay()).toInt()
        val finalPage = TodoPending.query(state,end,"all",overdue,23)
        assertEquals(23L,finalPage["revision"])
        assertEquals(overdue,finalPage["overdue"])
        assertEquals(1,finalPage["dueToday"])
        assertEquals(false,finalPage["more"])
        assertEquals(listOf("overdue","undated"),entries(finalPage).map{it["group"]})
        assertEquals("2000-01-01",entries(finalPage).first()["day"])
        assertTrue(entries(TodoPending.query(state,end,"all",Int.MAX_VALUE,23)).isEmpty())
    }

    @Test fun adjacentPagesDoNotSkipOrRepeatRowsAtMonthAndYearBoundaries() {
        val state=TodoState()
        val today=LocalDate.of(2028,3,1)
        state.patch("daily","item",task(today.minusDays(120)),1)
        val first=TodoPending.query(state,today,"overdue",0,7)
        val next=TodoPending.query(state,today,"overdue",60,7)
        assertEquals(true,first["more"])
        assertEquals(false,next["more"])
        assertEquals("2028-02-29",entries(first).first()["day"])
        val all=entries(first)+entries(next)
        assertEquals(120,all.size)
        assertEquals((1L..120L).map{today.minusDays(it).toString()},all.map{it["day"]})
    }

    @Test fun refreshingTheSecondPageKeepsVisibleOccurrencesAndSkipsCompletedOnes() {
        val state = TodoState()
        val today = LocalDate.of(2028,3,1)
        state.patch("daily","item",task(today.minusDays(131)),1)
        val loaded = TodoPending.query(state,today,"overdue",0,7,pages=2)
        assertEquals(120,entries(loaded).size)
        val checked = entries(loaded)[72]
        TodoPending.complete(state,JSONObject(checked))
        val refreshed = TodoPending.query(state,today,"overdue",0,8,pages=2)
        val visible = entries(refreshed)
        assertEquals(120,visible.size)
        assertEquals(true,refreshed["more"])
        assertEquals(120,visible.map{it["key"]}.distinct().size)
        assertFalse(visible.any{it["key"]==checked["key"]})
        assertEquals(entries(loaded)[73]["key"],visible[72]["key"])
        val summary = TodoPending.query(state,today,"summary",0,8)
        assertTrue(entries(summary).isEmpty())
        assertEquals(refreshed["overdue"],summary["overdue"])
        assertEquals(1,summary["dueToday"])
        assertEquals(130,summary["overdue"])
    }

    @Test fun weeklyChecklistKeepsOneFuturePerParentAcrossRuleRevisions() {
        val state=TodoState()
        val today=LocalDate.of(2026,12,15)
        state.patch("weekly","routine",JSONObject().put("created",10L),0)
        for ((index, date) in listOf(today, today.plusDays(7)).withIndex()) {
            val checks=JSONArray().put(JSONObject().put("id","aaaaaaaaaaaaaaaa").put("content","第一项"))
                .put(JSONObject().put("id","bbbbbbbbbbbbbbbb").put("content","第二项"))
            val definition=JSONObject().put("enabled",true).put("minute",540).put("content","清单 $index")
                .put("days",JSONArray(listOf(2,4))).put("zone","Asia/Shanghai").put("checks",checks)
            state.patch("rule_$index","routineRule",JSONObject().put("parent","weekly")
                .put("day",date.toString()).put("definition",definition),0)
        }
        TodoChecklist.apply(state,JSONObject().put("id","weekly").put("day",today.toString())
            .put("ruleKey","2-0").put("item","aaaaaaaaaaaaaaaa").put("done",true),"check",0)
        for((id,day) in listOf("today_pic" to today,"later_pic" to today.plusDays(2),"removed_pic" to today)){
            TodoChecklist.ensureDay(state,"weekly",day.toString(),0)
            state.patch(id,"attachment",JSONObject().put("parent",TodoRoutines.dayId("weekly",day.toString()))
                .put("name","截图.png").put("size",120).put("sha","ac".repeat(32)).put("created",100L),0)
        }
        state.delete("removed_pic")
        val reads=mutableListOf<String>()
        val result=TodoPending.page(state,today,"all",0,1){reads.add(it.id);it.id=="today_pic"}
        val visible=entries(result.data)
        assertEquals(listOf("today_pic","later_pic"),reads)
        assertEquals("today_pic",result.assets.getValue(visible.first()["key"].toString()).single().id)
        assertFalse(result.assets.getValue(visible.last()["key"].toString()).single().available)
        assertTrue(TodoPending.page(state,today,"summary",0,1){error("summary must not open files")}.assets.isEmpty())
        assertEquals(setOf("today_pic"),TodoPending.page(state,today,"today",0,1){
            check(it.id=="today_pic");true
        }.assets.values.flatten().map{it.id}.toSet())
        assertEquals(listOf("today","future"),visible.map{it["group"]})
        assertEquals(1,visible.first()["checksDone"])
        assertEquals(2,visible.first()["checksTotal"])
        assertEquals(false,visible.first()["canToggle"])
        assertEquals(today.plusDays(2).toString(),visible.last()["day"])
        assertEquals("清单 0",visible.last()["text"])
    }
}
