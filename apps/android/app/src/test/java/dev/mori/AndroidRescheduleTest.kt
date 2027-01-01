package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class AndroidRescheduleTest {
    private fun sample(repeat: String="once") = TodoState().also { state ->
        val schedule = JSONObject().put("day","2026-11-17").put("minute",585)
            .put("zone","America/New_York").put("repeat",repeat)
        state.patch("earlier","item",JSONObject().put("type","task").put("title","交接")
            .put("labels",JSONArray().put("办公")).put("schedule",schedule),1)
    }

    @Test fun overdueButtonOnlyMovesTheDateAndReturnsAReversibleVersion() {
        val state=sample()
        val row=state.find("earlier")!!
        val original=row.scheduleKey
        val moved=TodoActions.reschedule(state,"earlier","2026-12-15",original)
        assertEquals("2026-11-17",moved["previousDay"])
        assertEquals(row.scheduleKey,moved["scheduleKey"])
        assertNotEquals(original,row.scheduleKey)
        assertEquals(585,row.obj("schedule")!!.getInt("minute"))
        assertEquals("America/New_York",row.obj("schedule")!!.getString("zone"))
        assertEquals("2026-12-15",row.obj("schedule")!!.getString("day"))
        assertEquals(listOf("办公"),TodoDetails.labels(row))
        assertFalse(row.flag("done"))
        val clock=state.clock
        TodoActions.reschedule(state,row.id,"2026-12-15",row.scheduleKey)
        assertEquals(clock,state.clock)
        TodoActions.reschedule(state,row.id,moved.getValue("previousDay"),moved.getValue("scheduleKey"))
        assertEquals("2026-11-17",row.obj("schedule")!!.getString("day"))
    }
    @Test fun rejectedRequestsLeaveTheOriginalUntouched() {
        for (repeat in listOf("once","daily","weekly","weekdays")) {
            val state=sample(repeat)
            val before=state.json().toString()
            val key=state.find("earlier")!!.scheduleKey
            assertThrows(IllegalArgumentException::class.java) {
                TodoActions.reschedule(state,"earlier","2026-02-30",key)
            }
            assertThrows(IllegalStateException::class.java) {
                TodoActions.reschedule(state,"earlier","2026-12-15","stale")
            }
            if (repeat!="once") assertThrows(IllegalStateException::class.java) {
                TodoActions.reschedule(state,"earlier","2026-12-15",key)
            }
            assertEquals(before,state.json().toString())
        }
    }
}
