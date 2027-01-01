package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.time.LocalDate

class NativeRoutinesAndLinkTest {
    @Test fun dateMenuChangesOneOccurrenceWithoutLosingOtherDaysOrAttachments(){
        val state=TodoState()
        val first=LocalDate.of(2026,12,21)
        val day=first.plusDays(1)
        val draft=RoutineDraft(null,first,text="核对清单",weekdays=(1..7).toSet(),minute=540,zone="Asia/Shanghai")
        val request=draft.request()
        request.getJSONObject("definition").put("checks",JSONArray().put(
            JSONObject().put("id","1".repeat(16)).put("content","钥匙")))
        TodoRoutines.applyRule(state,draft.id,request)
        val date=day.toString()
        val parent=TodoRoutines.dayId(draft.id,date)
        TodoChecklist.ensureDay(state,draft.id,date,0)
        state.patch("photo","attachment",JSONObject().put("parent",parent).put("name","行程.jpg")
            .put("size",128).put("sha","a".repeat(64)).put("created",1L),0)
        fun on(at:LocalDate)=TaskDraft.routine(state,draft.id,at,
            TodoRoutines.key(checkNotNull(TodoRoutines.ruleOn(state,draft.id,at.toString()))))
        val stale=on(day)
        assertEquals("photo",stale.assets.single().id)
        assertTrue(on(first).assets.isEmpty())
        stale.copy(minute=630).withLabels(listOf("出行")).applyTo(state,emptyList())
        assertEquals(540,on(first).minute)
        assertEquals(630,on(day.plusDays(1)).minute)
        assertEquals(listOf("出行"),on(first).labelValues())
        assertTrue(runCatching{stale.deleteFrom(state)}.isFailure)
        assertEquals("1".repeat(16),TodoChecklist.items(TodoRoutines.ruleOn(state,draft.id,date))
            .single().getString("id"))
        val active=on(day)
        active.deleteFrom(state)
        assertEquals("skip",state.find(parent)?.obj("resolution")?.getString("action"))
        assertEquals(parent,state.find("photo")?.text("parent"))
        assertTrue(runCatching{active.deleteFrom(state)}.isFailure)
        assertEquals(630,on(day.plusDays(1)).minute)
        assertTrue(MoriEditor.deletion("测试",0,MoriEditor.REMOVE_OCCURRENCE).contains("其他日期仍按固定规则安排"))
    }

    @Test fun rulePriorityWeekdaysAndChecklistSurviveEdits(){
        val monday=LocalDate.of(2026,12,21)
        val state=TodoState()
        state.patch("routine","routine",JSONObject().put("created",1),0)
        fun add(id:String,day:LocalDate,enabled:Boolean){
            val def=JSONObject().put("content","检查记录").put("minute",540).put("enabled",enabled)
                .put("days",JSONArray(listOf(1,3))).put("zone","Asia/Shanghai")
                .put("checks",JSONArray().put(JSONObject().put("id","1".repeat(16)).put("content","核对附件")))
            state.patch(id,"routineRule",JSONObject().put("parent","routine").put("day",day.toString()).put("definition",def),0)
        }
        add("first",monday,true)
        add("pause",monday.plusDays(1),false)
        add("resume",monday.plusDays(7),true)
        val calendar=MoriToday.month(state,java.time.YearMonth.from(monday),9)
        assertEquals(1,calendar[20].total)
        assertEquals(0,calendar[22].total)
        assertEquals(1,calendar[27].total)
        val row=MoriRoutines.rows(state,monday).single()
        assertEquals(monday.plusDays(7),row.plan.next)
        assertTrue(row.plan.occurs)
        val edit=RoutineDraft.edit(row).copy(day=monday.plusDays(2),text="新安排")
        val request=edit.request()
        assertEquals(TodoRoutines.key(state.find("pause")!!),request.getString("expectedKey"))
        val definition=request.getJSONObject("definition")
        assertTrue(TodoRoutines.validDefinition(definition))
        assertEquals("1".repeat(16),definition.getJSONArray("checks").getJSONObject(0).getString("id"))
        assertEquals("Asia/Shanghai",definition.getString("zone"))
        add("newer",monday.plusDays(1),true)
        val changed=MoriRoutines.rows(state,monday.plusDays(2)).single()
        assertEquals("newer",changed.rule.id)
        assertNotEquals(changed.key,request.getString("expectedKey"))
        assertEquals(listOf("first","newer"),changed.plan.changes.map{it.id})
        assertEquals("first",MoriRoutines.rows(state,monday).single().rule.id)
    }

    @Test fun futureRuleSelectionAndStaleSaveUseTheVisibleTimeline(){
        val state=TodoState()
        val today=LocalDate.of(2026,12,21)
        val draft=RoutineDraft(null,today,text="核对收件箱",weekdays=(1..7).toSet(),zone="Asia/Shanghai")
        TodoRoutines.applyRule(state,draft.id,draft.request())
        val base=MoriRoutines.rows(state,today).single()
        val stale=RoutineDraft.edit(base).copy(text="另一个窗口中的内容").request()
        val later=RoutineDraft.edit(base).copy(day=today.plusDays(1),text="更新后的清单")
        val request=later.request()
        val key="a".repeat(16)
        request.getJSONObject("definition").put("checks",JSONArray().put(
            JSONObject().put("id",key).put("content","附件")))
        TodoRoutines.applyRule(state,draft.id,request)
        TodoRoutines.applyRule(state,draft.id,request) // idempotent retry
        assertTrue(runCatching { TodoRoutines.applyRule(state,draft.id,stale) }.isFailure)
        val first=today.plusDays(1).toString()
        state.patch(TodoChecklist.checkId(draft.id,first,key),"routineCheck",JSONObject()
            .put("parent",draft.id).put("day",first).put("item",key).put("done",true),0)
        val second=today.plusDays(2).toString()
        TodoRoutines.applyDay(state,draft.id,second,"skip",TodoRoutines.key(TodoRoutines.ruleOn(state,draft.id,second)!!),0)
        val current=MoriRoutines.rows(state,today).single()
        assertEquals(today.plusDays(3),current.plan.next)
        val edit=RoutineDraft.edit(current,current.future.single())
        assertEquals(today.plusDays(1),edit.day)
        assertEquals("更新后的清单",edit.text)
        assertEquals(key, edit.request().getJSONObject("definition").getJSONArray("checks").getJSONObject(0).getString("id"))
        assertTrue(MoriRoutines.rows(state,today.minusDays(1)).single().future.size==1)
        assertTrue(MoriRoutines.rows(state,today.plusDays(1)).single().done)
    }

    @Test fun smartCopyIsLocalAndProtectedRowsStayMasked(){
        val source="原文 https://example.org/a(b))，https://example.org/a(b)"
        val row=ClipboardHistoryRow("public",source,longArrayOf(1,0),1L,0,false)
        assertEquals(1,row.formats())
        assertEquals("https://example.org/a(b)",row.formatted(1))
        val masked=row.copy(secret=true)
        assertEquals(0,masked.formats())
        assertTrue(runCatching{masked.formatted(1)}.isFailure)
        assertEquals("中文段落 😀",MoriHistoryText.formatted("中文\n段落 😀",2))
        assertEquals("| A | B |\r\n| --- | --- |\r\n| 1 | 2 |",MoriHistoryText.formatted("A\tB\n1\t2",4))
        assertNull(MoriHistoryText.formatted("a\tb\nc",4))
        assertEquals(0xff00ffaaL,MoriHistoryText.swatch("#0fa"))
        assertEquals(-1L,MoriHistoryText.swatch("rgb(256,0,0)"))
    }

    @Test fun changingOwnersDoesNotRestartHealthyChannels(){
        assertFalse(LinkService.restore(true,true,true,true))
        assertFalse(LinkService.restore(true,true,false,false))
        assertTrue(LinkService.restore(true,true,true,false))
        val online=2 or 4 or 8 or 32 or 64 or 128 or 256
        assertEquals(0,MoriLink.service(3,online,4,4))
        assertEquals(3,MoriLink.service(3,online,3,4))
        assertEquals(4 or 8 or 32,MoriLink.service(4,online or 512,3,4))
        assertEquals(0,MoriLink.service(1,1,0,4))
        assertEquals(64,MoriLink.service(1,0,0,4))
    }
}
