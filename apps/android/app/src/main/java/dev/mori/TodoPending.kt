package dev.mori

import org.json.JSONObject
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId

internal object TodoPending {
    private val categories = arrayOf("", "today", "overdue", "future", "undated")
    private val lastDay = LocalDate.of(2099, 12, 31)
    internal const val pageSize = 60
    private fun bit(day: LocalDate) = 1 shl (day.dayOfWeek.value - 1)

    private class Span(
        val row: TodoRow,
        val rule: TodoRow?,
        val start: LocalDate,
        val end: LocalDate,
        val weekdays: Int,
        val checks: List<String> = emptyList(),
    ) {
        val handled = mutableSetOf<LocalDate>()

        fun occurs(day: LocalDate) = day >= start && day <= end && weekdays and bit(day) != 0

        // Strip markup on demand, at most once per displayed revision.
        val text by lazy(LazyThreadSafetyMode.NONE) {
            TodoMarkup.plain(rule?.obj("definition")?.getString("content") ?: row.content)
        }
    }

    data class Page(val data: Map<String, Any>, val assets: Map<String, List<TaskAsset>>)

    fun query(state: TodoState, today: LocalDate, group: String, offset: Int, revision: Long, pages: Int = 1) =
        page(state, today, group, offset, revision, pages).data

    // Keep the wire payload free of local files. A plain count or a legacy
    // query never touches the file system. Only resolve the requested page.
    fun page(state: TodoState, today: LocalDate, group: String, offset: Int, revision: Long,
             pages: Int = 1, has: ((TodoRow) -> Boolean)? = null): Page {
        val assets = mutableMapOf<String, List<TaskAsset>>()
        val resolved = mutableMapOf<String, List<TaskAsset>>()
        val live = state.rows.filterNot { it.deleted }.associateBy { it.id }
        val children = live.values.groupBy { it.text("parent") }
        val spans = mutableListOf<Span>()
        val undated = mutableListOf<TodoRow>()
        val skipped = setOf("skip", "dismiss")
        for (row in live.values.sortedBy { it.id }) {
            val related = children[row.id].orEmpty()
            if (row.kind == "routine") {
                val changedDays = related.asSequence().filter { it.kind == "routineDay" || it.kind == "routineCheck" }
                    .map { LocalDate.parse(it.text("day")) }.toSet()
                for ((rule, start, end) in TodoRoutines.timeline(related.filter { it.kind == "routineRule" })) {
                    val def = rule.obj("definition")!!
                    if (!def.getBoolean("enabled")) continue
                    val days = def.getJSONArray("days")
                    val mask = (0 until days.length()).fold(0) { bits, i -> bits or (1 shl (days.getInt(i) - 1)) }
                    val checks = TodoChecklist.items(rule).map { it.getString("id") }
                    val span = Span(row, rule, start, end, mask, checks)
                    for (day in changedDays) {
                        if (!span.occurs(day)) continue
                        val key = day.toString()
                        val action = live[TodoRoutines.dayId(row.id, key)]?.obj("resolution")?.optString("action")
                        val done = if (checks.isEmpty()) action == "complete" else checks.all {
                            live[TodoChecklist.checkId(row.id, key, it)]?.flag("done") == true
                        }
                        if (done || action in skipped) span.handled.add(day)
                    }
                    spans.add(span)
                }
                continue
            }
            if (row.kind != "item" || row.flag("done")) continue
            val schedule = row.obj("schedule")
            if (schedule == null) {
                undated.add(row)
                continue
            }
            val start = LocalDate.parse(schedule.getString("day"))
            val repeat = schedule.getString("repeat")
            val mask = when (repeat) { "weekdays" -> 31; "weekly" -> bit(start); else -> 127 }
            val span = Span(row, null, start, if (repeat == "once") start else lastDay, mask)
            if (repeat != "once") {
                val zone = ZoneId.of(schedule.getString("zone"))
                for (occurrence in related) {
                    if (occurrence.kind != "occurrence" || occurrence.obj("resolution")?.optString("action") != "complete") continue
                    val due = occurrence.number("due")
                    if (occurrence.id != TodoState.occurrenceId(row, due)) continue
                    val day = Instant.ofEpochMilli(due).atZone(zone).toLocalDate()
                    if (span.occurs(day)) span.handled.add(day)
                }
            }
            spans.add(span)
        }

        fun entry(row: TodoRow, day: String, category: String, text: String, span: Span? = null): Map<String, Any> {
            val checks = span?.checks.orEmpty()
            val rule = span?.rule
            val schedule = row.obj("schedule")
            val key = "${row.kind}:${row.id}" + if (day.isEmpty()) "" else ":$day"
            if (has != null) {
                val owner = if (rule == null) row.id else TodoRoutines.dayId(row.id, day)
                val related = children[owner]
                if (related != null && TodoChecklist.attachmentParent(owner, live::get)) {
                    val files = resolved.getOrPut(owner) {
                        related.filter { it.kind == "attachment" }.sortedBy { it.number("created") }
                            .map { it.taskAsset(has(it)) }
                    }
                    if (files.isNotEmpty()) assets[key] = files
                }
            }
            return mapOf(
                "key" to key,
                "id" to row.id, "kind" to row.kind, "day" to day, "group" to category, "text" to text,
                "scheduleKey" to row.scheduleKey, "ruleKey" to (rule?.let(TodoRoutines::key) ?: ""),
                "canToggle" to checks.isEmpty(), "checksTotal" to checks.size,
                "checksDone" to checks.count { live[TodoChecklist.checkId(row.id, day, it)]?.flag("done") == true },
                "labels" to TodoDetails.labels(row), "relatedPerson" to (row.details["relatedPerson"]?.value as? String ?: ""),
                "minute" to (rule?.obj("definition")?.getInt("minute") ?: schedule?.getInt("minute") ?: -1),
                "repeat" to (if (rule != null) "routine" else schedule?.getString("repeat") ?: "once"),
            )
        }

        // Keep time-zone conversion, workspace IDs, text and attachment
        // references on Android. Rust receives only date/rank metadata.
        val ranks = if (group == "summary") emptyMap() else TodayTodo.dayRanks(state, today.toString())
        val size = 5 + spans.size * 7 + spans.sumOf { it.handled.size }
        val data = LongArray(maxOf(size, 3 + pageSize * 3))
        data[0] = today.toEpochDay()
        data[1] = when (group) {
            "today" -> 1L
            "overdue" -> 2L
            "future" -> 3L
            "summary" -> 6L
            else -> 0L
        }
        data[2] = offset.toLong()
        data[3] = spans.size.toLong()
        data[4] = undated.size.toLong()
        var p = 5
        var owner = 0L
        for ((index, span) in spans.withIndex()) {
            if (index > 0 && span.row.id != spans[index - 1].row.id) owner++
            data[p++] = owner
            data[p++] = span.start.toEpochDay()
            data[p++] = span.end.toEpochDay()
            data[p++] = span.weekdays.toLong()
            data[p++] = (ranks[span.row.id] ?: Int.MAX_VALUE).toLong()
            data[p++] = span.row.number("created")
            data[p++] = span.handled.size.toLong()
            if (span.handled.isNotEmpty()) {
                for (day in span.handled.sorted()) data[p++] = day.toEpochDay()
            }
        }
        // An in-place page overwrites at most 3 + 60 * 3 words. Keep that
        // prefix only when rebuilding multiple loaded pages of one revision.
        val header = if (pages > 1) data.copyOf(3 + pageSize * 3) else null
        val page = ArrayList<Map<String, Any>>()
        for (part in 0 until pages) {
            if (part > 0) {
                header!!.copyInto(data)
                data[2] = offset.toLong() + page.size
            }
            val count = MoriSync.pendingPage(data, data.size)
            check(count in 0..pageSize) { "无法读取待办，请刷新列表。" }
            repeat(count) { n ->
                val start = 3 + 3 * n
                val category = data[start].toInt()
                val index = data[start + 1].toInt()
                page += if (category == 4) {
                    val row = undated[index]
                    entry(row, "", categories[category], TodoMarkup.plain(row.content))
                } else {
                    val span = spans[index]
                    val day = LocalDate.ofEpochDay(data[start + 2])
                    entry(span.row, day.toString(), categories[category], span.text, span)
                }
            }
            if (data[2] == 0L || count == 0) break
        }
        return Page(mapOf(
            "revision" to revision, "entries" to page, "more" to (data[2] != 0L),
            "overdue" to data[0].toInt(), "dueToday" to data[1].toInt(),
        ), assets)
    }

    fun complete(state: TodoState, args: JSONObject, actor: Int = 0) {
        val id = args.optString("id")
        val day = args.optString("day")
        val row = state.find(id) ?: error("事项已移除，请刷新列表。")
        val now = System.currentTimeMillis()
        val resolution = JSONObject().put("action", "complete").put("at", now)
        if (row.kind == "routine") {
            val rule = TodoChecklist.guard(state, id, day, args.optString("ruleKey"))
            check(TodoChecklist.items(rule).isEmpty()) { "请在事项的原日期逐项勾选清单。" }
            if (TodoChecklist.handled(state, id, day, rule)) return
            state.patch(TodoRoutines.dayId(id, day), "routineDay", JSONObject().put("parent", id).put("day", day).put("resolution", resolution), actor)
            return
        }
        check(row.kind == "item" && row.scheduleKey == args.optString("scheduleKey")) { "事项安排已变化，请刷新列表。" }
        if (row.flag("done")) return
        val schedule = row.obj("schedule")
        if (schedule != null && schedule.getString("repeat") != "once") {
            val due = TodoActions.dueOnDay(row, day) ?: error("当天没有这条重复事项。")
            state.patch(TodoState.occurrenceId(row, due), "occurrence", JSONObject().put("parent", id).put("due", due).put("resolution", resolution), actor)
        } else {
            check(schedule?.optString("day").orEmpty() == day) { "事项日期已变化，请刷新列表。" }
            state.patch(id, "item", JSONObject().put("done", true), actor)
        }
    }
}
