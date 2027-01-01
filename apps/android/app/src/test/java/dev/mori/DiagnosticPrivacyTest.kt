package dev.mori

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class DiagnosticPrivacyTest {
    @Test fun oldMessagesAndUnknownFieldsNeverReachSharedReports() {
        val rows = JSONArray()
        for (event in listOf("SERVICE_REFRESHED", "SEND_FAILED:WIFI_REQUIRED",
            "SEND_FAILED:private content", "code 123456")) {
            rows.put(JSONObject().put("at", 100).put("event", event)
                .put("screenOn", true).put("idle", "private").put("body", "123456"))
        }
        val safe = Diagnostics.events(rows.toString())
        assertEquals("SERVICE_REFRESHED", safe.getJSONObject(0).getString("event"))
        assertEquals("SEND_FAILED:WIFI_REQUIRED", safe.getJSONObject(1).getString("event"))
        assertEquals("SEND_FAILED", safe.getJSONObject(2).getString("event"))
        assertEquals("UNKNOWN", safe.getJSONObject(3).getString("event"))
        assertTrue(safe.getJSONObject(0).getBoolean("screenOn"))
        for (field in listOf("123456", "private", "body", "idle")) assertFalse(safe.toString().contains(field))
    }

    @Test fun invalidRecordsAreSkippedAndHistoryIsBounded() {
        assertEquals(0, Diagnostics.events("not json").length())
        val rows = JSONArray()
        repeat(34) { rows.put(JSONObject().put("at", it+1).put("event", "APP_OPENED")) }
        val safe = Diagnostics.events(rows.toString())
        assertEquals(30, safe.length())
        assertEquals(5, safe.getJSONObject(0).getLong("at"))
    }
}
