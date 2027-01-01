package dev.mori

/** One active alarm, with the other due occurrences kept in the missed notification. */
internal class ReminderDelivery(
    occurrences: List<Pair<String, Long>>, seen: Set<String>, now: Long, armed: Long,
    ring: Boolean, active: String?
) {
    private val rows = occurrences.map { it.first }.toSet()
    val playing = active?.takeIf { it in rows }
    private val recent = occurrences.filter { (id, at) -> id !in seen && now - at in 0L..120_000L }
    // A normal refresh can overtake the alarm broadcast by a few milliseconds.
    // Keep those occurrences eligible until the actual receiver runs.
    private val waiting = if (playing == null && !ring && armed > 0L)
        recent.filter { it.second == armed }.mapTo(mutableSetOf()) { it.first }
    else emptySet()
    val awaitingAlarm = waiting.isNotEmpty()
    val seenAfter = rows - waiting
    val launch = if (playing == null && ring) recent.minByOrNull { it.second }?.first else null

    fun missed(started: Boolean): Set<String> = seenAfter.filterTo(linkedSetOf()) {
        it != playing && (!started || it != launch)
    }
}
