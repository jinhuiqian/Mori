package dev.mori

import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneId

/** The notification and widget header need counts alone. Only the scrolling
 * collection and its click validator need text and version digests. */
internal object MoriToday {
    init { System.loadLibrary("mori_android") }
    private external fun project(data: LongArray, used: Int): Int
    external fun accepts(flags: Int, revision: Long, currentRevision: Long,
                         generation: Long, currentGeneration: Long): Boolean

    private const val ROUTINE = 1L
    private const val COMPLETE = 2L
    private const val OMIT = 4L
    private const val TASK = 8L
    private const val REPEATED_DONE = 16L
    private const val DONE = 1L
    private const val TOGGLE = 2L
    private const val SKIPPED = 4L
    private const val TOGGLE_CHILDREN = 8L

    data class Summary(
        val day: String, val revision: Long = 0, val total: Int = 0, val completed: Int = 0,
        val paired: Boolean = true, val locked: Boolean = false, val error: String? = null,
    )

    private data class Group(
        val row: TodoRow, val flags: Long, val result: TodoRow?,
        val due: Long? = null, val rule: TodoRow? = null,
        val checks: List<JSONObject> = emptyList(), val finished: Int = 0,
    )

    fun summary(state: TodoState, day: String, revision: Long, zone: ZoneId = ZoneId.systemDefault()): Summary =
        Day(state, day, zone).build(revision, null)

    fun entries(state: TodoState, day: String, revision: Long, zone: ZoneId): List<TodayTodo.Entry> =
        ArrayList<TodayTodo.Entry>().also { Day(state, day, zone).build(revision, it) }

    fun entry(state: TodoState, day: String, key: String, zone: ZoneId = ZoneId.systemDefault()): TodayTodo.Entry? {
        // The existing ID alphabet excludes ':'. Resolve only the referenced
        // parent, then compare the full key again before returning its entry.
        val id = key.substringAfter(':', "").substringBefore(':')
        if (!TodoState.identifier.matches(id)) return null
        val rows = ArrayList<TodayTodo.Entry>()
        Day(state, day, zone).build(state.clock, rows, id)
        return rows.firstOrNull { it.key == key }
    }

    /** Only the scheduling fields are needed for the calendar lookup.
     * Legacy globally completed repeats still appear on their first date. */
    private fun occurrence(row: TodoRow, schedule: JSONObject,start:Long,end:Long): Long? {
        val active = if (!row.flag("done")) row else {
            val field = row.fields.getValue("schedule")
            val limited = if (schedule.getString("repeat") == "once") field else
                field.copy(value = JSONObject(schedule.toString()).put("repeat", "once"))
            TodoRow(row.id, "item", fields = linkedMapOf("schedule" to limited))
        }
        return TodoState.next(active, start, true)?.takeIf { it < end }
    }

    // Only while the calendar is open. Resolve immutable state once, partition
    // all-day records once and reuse the same Rust counts as the daily view.
    fun month(state:TodoState, month:java.time.YearMonth, revision:Long, zone:ZoneId=ZoneId.systemDefault(),
              checkActive:()->Unit={}):List<Summary>{
        require(month.year in 2000..2099)
        val prefix=month.toString()
        val start=month.atDay(1).atStartOfDay(zone).toInstant().toEpochMilli()
        val end=month.plusMonths(1).atDay(1).atStartOfDay(zone).toInstant().toEpochMilli()
        val index=HashMap<String,TodoRow>()
        val rules=ArrayList<TodoRow>()
        val scheduled=HashMap<String,MutableList<TodoRow>>()
        val recurring=ArrayList<TodoRow>()
        for(row in state.rows){
            if(row.deleted)continue
            when(row.kind){
                "routineRule"->rules.add(row)
                "routine"->recurring.add(row)
                "item"->{
                    val schedule=row.obj("schedule")?:continue
                    // Timed occurrences can cross the calendar boundary in another time zone.
                    val date=when{
                        schedule.getInt("minute")<0->schedule.getString("day")
                        schedule.getString("repeat")=="once"||row.flag("done")->{
                            val at=occurrence(row,schedule,start,end)?:continue
                            java.time.Instant.ofEpochMilli(at).atZone(zone).toLocalDate().toString()
                        }
                        else->{recurring.add(row);continue}
                    }
                    if(date.startsWith(prefix))scheduled.getOrPut(date){ArrayList()}.add(row)
                }
                else->index[row.id]=row
            }
        }
        return List(month.lengthOfMonth()){i->
            checkActive()
            val date=month.atDay(i+1).toString()
            val timed=scheduled[date]?.let{recurring+it}?:recurring
            Day(state,date,zone,timed,index,rules).build(revision,null)
        }
    }

    private class Day(private val state: TodoState, private val day: String, zone: ZoneId,
                      private val candidates:List<TodoRow> = state.rows,
                      existing:Map<String,TodoRow>?=null,changes:List<TodoRow> = state.rows) {
        init { require(TodoState.validDay(day)) }
        private val date = LocalDate.parse(day)
        private val start = date.atStartOfDay(zone).toInstant().toEpochMilli()
        private val end = date.plusDays(1).atStartOfDay(zone).toInstant().toEpochMilli()
        private val index by lazy(LazyThreadSafetyMode.NONE) {
            existing?:state.rows.asSequence().filterNot { it.deleted }.associateBy { it.id }
        }
        private val rules by lazy(LazyThreadSafetyMode.NONE) { TodoRoutines.rulesOn(changes, day) }
        private fun checkRow(id: String, entry: JSONObject) =
            index[TodoChecklist.checkId(id, day, entry.getString("id"))]

        fun build(revision: Long, entries: MutableList<TodayTodo.Entry>?, target: String? = null): Summary {
            val groups = if (entries == null) null else ArrayList<Group>()
            val capacity = if (target == null) candidates.size else 1
            val plan = LongArray(2 + capacity * if (groups == null) 3 else 5)
            var used = 2
            fun append(flags: Long, checks: Int, finished: Int) {
                plan[used++] = flags
                plan[used++] = checks.toLong()
                plan[used++] = finished.toLong()
            }
            for (row in if (target == null) candidates else listOfNotNull(state.find(target))) {
                if (row.deleted) continue
                when (row.kind) {
                    "item" -> {
                        val schedule = row.obj("schedule") ?: continue
                        val due = if (schedule.getInt("minute") < 0) {
                            if (schedule.getString("day") != day) continue
                            null
                        } else occurrence(row, schedule,start,end) ?: continue
                        val recurring = due != null && schedule.getString("repeat") != "once"
                        val resolution = if (due != null && (recurring || groups != null))
                            index[TodoState.occurrenceId(row, due)] else null
                        var flags = if (row.flag("done")) COMPLETE else 0L
                        if (row.text("type") == "task") flags = flags or TASK
                        if (recurring && resolution?.obj("resolution")?.optString("action") == "complete")
                            flags = flags or REPEATED_DONE
                        if (groups == null) append(flags, 0, 0)
                        else groups.add(Group(row, flags, resolution, due))
                    }
                    "routine" -> {
                        val rule = rules[row.id] ?: continue
                        if (!TodoRoutines.occurs(rule, day)) continue
                        val checks = TodoChecklist.items(rule)
                        val result = index[TodoRoutines.dayId(row.id, day)]
                        val flags = ROUTINE or when (result?.obj("resolution")?.optString("action")) {
                            "complete" -> COMPLETE
                            "skip", "dismiss" -> OMIT
                            else -> 0L
                        }
                        val finished = checks.count { checkRow(row.id, it)?.flag("done") == true }
                        if (groups == null) append(flags, checks.size, finished)
                        else groups.add(Group(row, flags, result, rule = rule, checks = checks, finished = finished))
                    }
                }
            }
            if (groups != null) {
                plan[0] = 1
                val ranks = if (target == null) TodayTodo.dayRanks(state, day) else emptyMap()
                // Only displayed groups need ordinal IDs. Never pass the ID itself.
                groups.sortBy { it.row.id }
                for (group in groups) {
                    append(group.flags, group.checks.size, group.finished)
                    plan[used++] = (ranks[group.row.id] ?: Int.MAX_VALUE).toLong()
                    plan[used++] = group.row.number("created")
                }
            }
            val count = project(plan, used)
            check(count == (groups?.size ?: 0))
            if (entries != null && groups != null) {
                repeat(count) { i ->
                    addRows(entries, groups[plan[2 + 2 * i].toInt()], plan[3 + 2 * i])
                }
            }
            return Summary(day, revision, plan[0].toInt(), plan[1].toInt())
        }

        private fun addRows(rows: MutableList<TodayTodo.Entry>, group: Group, state: Long) {
            val row = group.row
            val rule = group.rule
            val done = state and DONE != 0L
            val toggle = state and TOGGLE != 0L
            if (rule == null) {
                val body=TodoMarkup.render(row.content)
                rows.add(TodayTodo.Entry("item:" + row.id, "item", row.id, body.text,
                    done, toggle, scheduleKey = row.scheduleKey, due = group.due, formatting=body.runs,
                    version = TodayTodo.version(row.json(), group.result?.json())))
                return
            }
            val key = TodoRoutines.key(rule)
            val content = TodoMarkup.render(rule.obj("definition")!!.getString("content"))
            val ruleVersion = rule.json().toString()
            val resultVersion = group.result?.fields?.get("resolution")?.json()?.toString()
            rows.add(TodayTodo.Entry("routine:" + row.id, "routine", row.id, content.text,
                done, toggle, ruleKey = key, checksDone = group.finished, checksTotal = group.checks.size,
                skipped = state and SKIPPED != 0L, formatting=content.runs, version = TodayTodo.version(ruleVersion, resultVersion)))
            for (entry in group.checks) {
                val id = entry.getString("id")
                val child = checkRow(row.id, entry)
                val check=TodoMarkup.render(entry.getString("content"))
                rows.add(TodayTodo.Entry("check:" + row.id + ":" + id, "check", row.id,
                    check.text, child?.flag("done") == true,
                    state and TOGGLE_CHILDREN != 0L, 1, id, key,
                    formatting=check.runs, version = TodayTodo.version(ruleVersion, resultVersion, child?.json())))
            }
        }
    }
}
