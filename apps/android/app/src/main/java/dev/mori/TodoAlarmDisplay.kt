package dev.mori

import android.app.KeyguardManager
import android.content.Context
import android.content.Intent
import org.json.JSONObject
import java.util.UUID
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val alertClock = DateTimeFormatter.ofPattern("HH:mm")
private val alertDay = DateTimeFormatter.ofPattern("M月d日")
private val alertYear = DateTimeFormatter.ofPattern("yyyy年M月d日")

internal fun reminderWhen(row:JSONObject,today:LocalDate,zone:ZoneId):String {
    val at=row.getLong("at")
    val local=Instant.ofEpochMilli(at).atZone(zone)
    val date=local.toLocalDate()
    val day=when {
        date==today -> "今天"
        date==today.minusDays(1) -> "昨天"
        date.year==today.year -> alertDay.format(date)
        else -> alertYear.format(date)
    }
    return "$day "+alertClock.format(local)+if(at>row.getLong("due")) " · 已推迟" else ""
}

internal fun missedLines(rows:List<JSONObject>,now:Long,zone:ZoneId=ZoneId.systemDefault()):List<String>{
    val today=Instant.ofEpochMilli(now).atZone(zone).toLocalDate()
    // TodoActions.pending is ordered from earliest to latest. Only format
    // the newest three lines, with no attachment or note in the notification.
    return rows.asReversed().take(3).map { row->
        val title=row.optString("title").lineSequence().first().trim().ifEmpty{"待办提醒"}
        val cut=if(title.length>84&&title[83].isHighSurrogate())83 else 84
        reminderWhen(row,today,zone)+"  "+if(title.length>cut)title.take(cut)+"…" else title
    }
}

/** A new occurrence gets a new token. Old buttons must never act on a later reminder. */
internal data class TodoAlarmEvent(
    val peer: String,
    val key: String,
    val generation: Long,
    val token: String = UUID.randomUUID().toString()
) {
    fun workspace(context: Context) = Intent(context, MainActivity::class.java)
        .putExtra("openTodos", true)
        .putExtra("todoAlarmToken", token)
        .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)

    fun matches(intent: Intent) = intent.getStringExtra("todoAlarmToken") == token

    fun target(context: Context): Map<String, Any>? = synchronized(Bridge) {
        if (context.getSystemService(KeyguardManager::class.java).isDeviceLocked ||
            generation != Bridge.presentationGeneration.get() ||
            TodoReminders.ringing.value?.event != this) return@synchronized null
        val row = TodoReminders.active(context, peer, key) ?: return@synchronized null
        val day = row.optString("day")
        // Jump to the actual occurrence, including yesterday's snoozed checklist.
        // A widget body tap uses the editor. An alarm opens the row for checking.
        mapOf(
            "id" to row.getString("id"),
            "kind" to if (day.isEmpty()) "item" else "routine",
            "day" to day.ifEmpty { row.getString("occurrenceDay") },
            "original" to true
        )
    }
}

internal data class TodoAlarmDisplay(
    val event: TodoAlarmEvent,
    val at: Long,
    val title: String,
    val detail: String,
    val checklist: Boolean,
    val remaining: Int
) {
    companion object {
        fun key(row: JSONObject) =
            "${row.getString("id")}_${row.getString("scheduleKey")}_${row.getLong("due")}_${row.getLong("at")}"

        fun read(event: TodoAlarmEvent, rows: List<JSONObject>): TodoAlarmDisplay? {
            val row = rows.firstOrNull { key(it) == event.key } ?: return null
            val text = row.optString("title").trim()
            val title = text.lineSequence().first().trim().ifEmpty { "待办提醒" }
            val detail = listOf(text.drop(title.length), row.optString("body"))
                .map { it.trim() }.filter { it.isNotEmpty() }.distinct().joinToString("\n")
            return TodoAlarmDisplay(event, row.getLong("at"), title, detail,
                row.optBoolean("checklist"), rows.size - 1)
        }
    }
}
