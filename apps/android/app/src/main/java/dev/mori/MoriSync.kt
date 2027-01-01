package dev.mori

/**
 * Map Android records to the shared Rust merge contract. Only integer clocks,
 * policy bits, sizes and row indices cross JNI. IDs, field names, task bodies,
 * clipboard contents and the encrypted store remain in the Android layer.
 */
internal object MoriSync {
    init { System.loadLibrary("mori_android") }

    private external fun mergeClipboard(data: LongArray, used: Int, now: Long): Int
    private external fun pruneClipboard(data: LongArray, used: Int, now: Long): Int
    private external fun mergeTodos(data: LongArray, used: Int): Int
    external fun exchange(state: LongArray, history: Boolean, event: Int, index: Long, value: Long): Int
    external fun pendingPage(data: LongArray, used: Int): Int
    external fun clipboardDelivery(state: LongArray, event: Int, argument: Long, flags: Int): Int
    external fun companionOutbox(state: LongArray, event: Int, kind: Int, bytes: Int, mask: Long): Int

    private const val TODO_BATCH = 256
    private const val TODO_INSERT = 0x8000
    private const val TODO_DELETE = 0x4000
    private const val TODO_KIND = -2

    private fun flag(value: Boolean) = if (value) 1L else 0L

    // A normal append adds a unique, newer timestamp to a previously sorted
    // list. In that case every tie already has the correct ordinal ID order.
    private fun ordered(rows: List<ClipboardHistoryRow>): List<ClipboardHistoryRow> {
        for (i in 1..rows.lastIndex) {
            val previous = rows[i - 1]
            val current = rows[i]
            if (i == rows.lastIndex && current.at > rows[0].at) break
            if (previous.at < current.at || (previous.at == current.at && previous.id > current.id)) {
                return rows.sortedBy { it.id }
            }
        }
        return rows
    }

    fun prune(rows: List<ClipboardHistoryRow>, now: Long): MutableList<ClipboardHistoryRow> {
        if (rows.isEmpty()) return mutableListOf()
        val source = ordered(rows)
        val data = LongArray(source.size * 2)
        for (i in source.indices) {
            data[i * 2] = source[i].at
            data[i * 2 + 1] = source[i].estimatedStorageBytes()
        }
        val count = pruneClipboard(data, data.size, now)
        require(count in 0..minOf(source.size, 1000)) { "history_size" }
        return MutableList(count) { source[data[it].toInt()] }
    }

    private fun header(data: LongArray, pos: Int, state: ClipboardHistoryState) {
        state.vector.copyInto(data, pos)
        state.epoch.copyInto(data, pos + 2)
        state.policy.copyInto(data, pos + 4)
        state.sensitivePolicy.copyInto(data, pos + 6)
        data[pos + 8] = flag(state.recording)
        data[pos + 9] = flag(state.sensitive)
    }

    private fun row(data: LongArray, pos: Int, record: ClipboardHistoryRow?) {
        if (record == null) return
        record.dots.copyInto(data, pos)
        data[pos + 2] = record.at
        data[pos + 3] = record.source.toLong()
        data[pos + 4] = flag(record.secret)
        data[pos + 5] = record.estimatedStorageBytes()
    }

    fun merge(target: ClipboardHistoryState, incoming: ClipboardHistoryState, now: Long) {
        incoming.validate()
        val local = target.rows.associateBy { it.id }
        val remote = incoming.rows.associateBy { it.id }
        val keys = (local.keys + remote.keys).sorted()
        val data = LongArray(20 + 12 * keys.size)
        header(data, 0, target)
        header(data, 10, incoming)
        for ((i, key) in keys.withIndex()) {
            row(data, 20 + i * 12, local[key])
            row(data, 26 + i * 12, remote[key])
        }

        val count = mergeClipboard(data, data.size, now)
        require(count in 0..minOf(keys.size, 1000)) { "history_state" }
        val merged = MutableList(count) { n ->
            val i = 10 + 5 * n
            val key = keys[data[i].toInt()]
            val record = if (data[i + 1] == 0L) local.getValue(key) else remote.getValue(key)
            record.merged(longArrayOf(data[i + 2], data[i + 3]), data[i + 4] != 0L)
        }
        target.vector = data.copyOfRange(0, 2)
        target.epoch = data.copyOfRange(2, 4)
        target.policy = data.copyOfRange(4, 6)
        target.sensitivePolicy = data.copyOfRange(6, 8)
        target.recording = data[8] != 0L
        target.sensitive = data[9] != 0L
        target.rows = merged
    }

    private fun tag(field: TodoField?) = if (field == null) 0L else field.clock * 2L + field.actor

    private fun fieldTags(
        data: LongArray, position: Int, local: Map<String, TodoField>, remote: Map<String, TodoField>
    ): Int {
        var i = position
        for ((key, field) in remote) {
            data[i++] = tag(local[key])
            data[i++] = tag(field)
        }
        return i
    }

    private fun copyFields(
        mask: Int, start: Int, local: MutableMap<String, TodoField>, remote: Map<String, TodoField>
    ) {
        var bit = start
        for ((key, field) in remote) {
            if (mask and (1 shl bit) != 0) local[key] = field.copyValue()
            bit++
        }
    }

    private fun masks(local: Map<String, TodoRow>, incoming: List<TodoRow>): IntArray {
        val result = IntArray(incoming.size)
        // One 60 KiB work buffer at most, even with a 20,000-row workspace.
        val data = LongArray(1 + 30 * minOf(TODO_BATCH, incoming.size))
        for (start in incoming.indices step TODO_BATCH) {
            val count = minOf(TODO_BATCH, incoming.size - start)
            data[0] = count.toLong()
            var pos = 1
            for (i in start until start + count) {
                val source = incoming[i]
                val target = local[source.id]
                val flags = flag(target != null) or
                    (flag(target != null && target.kind != source.kind) shl 1) or
                    (flag(target?.deleted == true) shl 2) or
                    (flag(source.deleted) shl 3)
                data[pos++] = flags
                if (target == null || flags != 1L) {
                    data[pos++] = 0
                } else {
                    data[pos++] = (source.fields.size + source.details.size).toLong()
                    pos = fieldTags(data, pos, target.fields, source.fields)
                    pos = fieldTags(data, pos, target.details, source.details)
                }
            }
            val produced = mergeTodos(data, pos)
            require(produced != TODO_KIND) { "todo_kind" }
            require(produced == count) { "todo_state" }
            for (i in 0 until count) result[start + i] = data[i].toInt()
        }
        return result
    }

    fun merge(target: TodoState, incoming: TodoState) {
        incoming.validate()
        val byId = target.rows.associateBy { it.id }
        // Resolve every page before applying a single change. A malformed
        // record on a later page cannot leave earlier pages half-merged.
        val masks = masks(byId, incoming.rows)
        for ((i, source) in incoming.rows.withIndex()) {
            when (val mask = masks[i]) {
                TODO_INSERT -> target.rows.add(source.copyRow())
                TODO_DELETE -> byId.getValue(source.id).apply {
                    deleted = true
                    fields.clear()
                    details.clear()
                }
                0 -> Unit
                else -> {
                    val row = byId.getValue(source.id)
                    copyFields(mask, 0, row.fields, source.fields)
                    copyFields(mask, source.fields.size, row.details, source.details)
                }
            }
        }
        target.clock = maxOf(target.clock, incoming.clock)
        target.rows.sortBy { it.id }
        target.validate()
    }
}
