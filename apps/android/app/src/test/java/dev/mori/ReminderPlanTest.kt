package dev.mori

import org.junit.Assert.*
import org.junit.Test

class ReminderPlanTest {
    private val rows = listOf("old" to 1L, "first" to 150_000L, "second" to 150_000L)

    @Test fun earlyRefreshNeitherConsumesNorDuplicatesImminentAlarms() {
        val before = ReminderDelivery(rows, emptySet(), 150_050, 150_000, false, null)
        assertTrue(before.awaitingAlarm)
        assertNull(before.launch)
        assertEquals(setOf("old"), before.seenAfter)
        assertEquals(setOf("old"), before.missed(false))
        val next = ReminderDelivery(rows, before.seenAfter, 150_090, 150_000, true, null)
        assertEquals("first", next.launch)
        assertEquals(setOf("old", "second"), next.missed(true))
    }

    @Test fun blockedAlertKeepsItsFallbackAndDoesNotRingOnDuplicateBroadcast() {
        val alarm = ReminderDelivery(rows, emptySet(), 150_050, 150_000, true, null)
        val all = setOf("first", "second", "old")
        assertEquals(all, alarm.missed(false))
        val duplicate = ReminderDelivery(rows, alarm.seenAfter, 151_050, 150_000, true, null)
        assertNull(duplicate.launch)
        assertEquals(all, duplicate.missed(false))
        assertFalse(ReminderDelivery(rows, alarm.seenAfter, 151_050, 150_000, false, null).awaitingAlarm)
    }

    @Test fun delayedItemOpensOnItsScheduledDayEvenWhenPhoneAndTaskUseDifferentZones() {
        val state = TodoState()
        val day = java.time.LocalDate.of(2026, 12, 26)
        val seed = TaskDraft.fresh(day, "合同到期").copy(minute = 1439)
        seed.applyTo(state, emptyList())
        val schedule = org.json.JSONObject().put("day", day.toString()).put("minute", 1439)
            .put("repeat", "daily").put("zone","America/Los_Angeles")
        state.patch(seed.id, "item", org.json.JSONObject().put("schedule", schedule), 0)
        val row = state.find(seed.id)!!
        val due = TodoActions.dueOnDay(row, day.toString())!!
        val at = due + 600_000L
        state.patch(TodoState.occurrenceId(row, due), "occurrence", org.json.JSONObject()
            .put("parent", seed.id).put("due", due)
            .put("resolution", org.json.JSONObject().put("action", "snooze").put("at", at)), 0)
        assertTrue(TodoActions.pending(state, at-1).isEmpty())
        assertEquals(at, TodoActions.nextAlarm(state, at-1))
        val item = TodoActions.pending(state, at).single()
        assertEquals(day.toString(), item.getString("occurrenceDay"))
        assertEquals(due, item.getLong("due"))
        assertEquals(at, item.getLong("at"))
    }

    @Test fun receivedAlarmUsesExactlyTheSnoozeThatWasVisible() {
        fun sample(name: String, at: Long) = org.json.JSONObject()
            .put("id", name).put("scheduleKey", "1-1").put("due", 1000).put("at", at)
            .put("title", "核对文件\n明早提交").put("body", "明早提交").put("checklist", true)
        val selected = sample("task", 1000)
        val event = TodoAlarmEvent("peer", TodoAlarmDisplay.key(selected), 2)
        val display = TodoAlarmDisplay.read(event, listOf(sample("other", 1000), selected))!!
        assertEquals("核对文件", display.title)
        assertEquals("明早提交", display.detail)
        assertEquals(1, display.remaining)
        assertTrue(display.checklist)
        assertNull(TodoAlarmDisplay.read(event, listOf(sample("task", 601000))))
    }

    @Test fun missedRemindersDistinguishIdenticalTitlesAndNeverCopyTheBody(){
        val zone=java.time.ZoneId.of("Asia/Shanghai")
        val day=java.time.LocalDate.of(2026,12,27)
        val now=day.atStartOfDay(zone).toInstant().toEpochMilli()
        fun sample(minutes:Int,delay:Int=0,name:String="同名事项")=org.json.JSONObject()
            .put("due",now+60000L*(minutes-delay)).put("at",now+60000L*minutes)
            .put("title",name+"\n后续备注").put("body","私密附件")
        val text=missedLines(listOf(sample(-10),sample(5,10),sample(60)),now+3600000,zone)
        assertEquals(listOf("今天 01:00  同名事项","今天 00:05 · 已推迟  同名事项","昨天 23:50  同名事项"),text)
        val long=missedLines(listOf(sample(-1,0,"a".repeat(83)+"📋待办")),now,zone).single()
        assertTrue(long.endsWith("a…") && long.none{it.isSurrogate()})
    }

    @Test fun freshOccurrenceDoesNotReplaceAnOpenReminder() {
        val alarm = ReminderDelivery(rows, setOf("old"), 150_050, 150_000, true, "old")
        assertNull(alarm.launch)
        assertEquals("old", alarm.playing)
        assertEquals(setOf("first", "second"), alarm.missed(false))
        assertTrue(ReminderDelivery(emptyList(), alarm.seenAfter, 150_051, 0, false, "old").missed(false).isEmpty())
    }

    @Test fun changedTimeDoesNotMatchAnObsoleteAlarmOrBlockANewOne() {
        val alarm = ReminderDelivery(rows, setOf("expired", "first"), 150_090, 150_000, true, "expired")
        assertNull(alarm.playing)
        assertEquals("second", alarm.launch)
        assertEquals(setOf("old", "first"), alarm.missed(true))
        assertNull(ReminderDelivery(rows, emptySet(), 270_001, 0, true, null).launch)
    }
}
