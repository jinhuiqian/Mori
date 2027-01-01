package dev.mori

import java.util.Random
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

/** Independent reference for retention and observed deletes. Synthetic records are
 * generated. These helpers deliberately do not call the native planners. */
class MoriSyncTest {
    private fun classicPrune(state: ClipboardHistoryState, now: Long) {
        var bytes = 0L
        state.rows = state.rows.asSequence()
            .filter { it.at > now - ClipboardHistoryState.AGE }
            .sortedWith(compareByDescending<ClipboardHistoryRow> { it.at }.thenBy { it.id })
            .take(1000).takeWhile {
                bytes += it.estimatedStorageBytes()
                bytes <= ClipboardHistoryState.BYTE_LIMIT - 4096
            }.toMutableList()
    }

    private fun referenceMerge(local: ClipboardHistoryState, remote: ClipboardHistoryState, now: Long) {
        val ep = ClipboardHistoryState.compare(local.epoch, remote.epoch)
        val left = local.rows.associateBy { it.id }
        val right = remote.rows.associateBy { it.id }
        val result = mutableListOf<ClipboardHistoryRow>()
        for (id in left.keys + right.keys) {
            val a = left[id]
            val b = right[id]
            if (a?.secret == true || b?.secret == true) {
                if (a != null) result.add(a.copyRow())
                continue
            }
            val dots = LongArray(2) { actor ->
                val x = a?.dots?.get(actor) ?: 0
                val y = b?.dots?.get(actor) ?: 0
                when {
                    x == y -> x
                    x > y -> if (x > remote.vector[actor]) x else 0
                    else -> if (y > local.vector[actor]) y else 0
                }
            }
            if (dots.all { it == 0L }) continue
            val chosen = if (a == null) b!! else if (b == null) a
                else if (a.at > b.at || a.at == b.at && a.source > b.source) a else b
            result.add(chosen.copy(dots=dots, secret=a?.secret == true || b?.secret == true))
        }
        local.rows = result
        if (ep < 0) local.epoch = remote.epoch.clone()
        for (i in 0..1) local.vector[i] = maxOf(local.vector[i],remote.vector[i])
        classicPrune(local,now)
    }

    @Test fun randomizedClipboardPreservesUnseenCopiesAndLocalPrivacyInBothDirections() {
        val now = System.currentTimeMillis()
        val rng = Random(86501)
        val ids = (0..18).associate { "演示-$it" to ClipboardHistoryState.id("演示-$it") }
        fun stamp() = longArrayOf(rng.nextInt(3).toLong(),rng.nextInt(2).toLong())
        fun state() = ClipboardHistoryState().apply {
            vector=longArrayOf(1L+rng.nextInt(18),1L+rng.nextInt(18))
            epoch=stamp();policy=stamp();sensitivePolicy=stamp()
            recording=rng.nextBoolean();sensitive=rng.nextBoolean()
            for ((text, id) in ids) {
                if (rng.nextBoolean()) continue
                val dots = LongArray(2) { i -> rng.nextInt(vector[i].toInt()+1).toLong() }
                if (dots.all { it == 0L }) dots[0] = 1
                val at = if (rng.nextInt(5)==0) now-ClipboardHistoryState.AGE else now-rng.nextInt(4)
                rows += ClipboardHistoryRow(id,text,dots,at,rng.nextInt(2),rng.nextBoolean())
            }
        }
        repeat(100) {
            val a=state()
            val b=state()
            for ((l,r) in listOf(a to b,b to a)) {
                val expected=l.copy()
                referenceMerge(expected,r,now)
                val actual=l.copy()
                actual.merge(r,now)
                assertTrue("clipboard diverged on input $it",actual.sameContents(expected))
                actual.validate()
            }
        }
    }

    @Test fun tiedRowsAndStrictAgeBoundaryMatchClassicRetention() {
        val now=System.currentTimeMillis()
        val source=ClipboardHistoryState()
        for (n in 0..1000) {
            val at = if (n==3) now-ClipboardHistoryState.AGE else now-n%7
            source.rows+=ClipboardHistoryRow(n.toString(),"text",longArrayOf(3,0),at,0,false)
        }
        val expected=source.copy()
        classicPrune(expected,now)
        source.prune(now)
        assertTrue(expected.sameContents(source))
    }

    private fun tasks(source: Boolean): TodoState {
        val state=TodoState(clock=1000)
        for (n in 0..615) {
            if (!source && n % 9 == 0) continue
            val task=TodoRow("row_$n","item")
            if (source && n%7==0 || !source && n%11==0) {
                task.deleted=true
            } else {
                val actor=if(source)1 else 0
                task.fields["title"]=TodoField(10,actor,"标题-$actor-$n")
                task.fields["type"]=TodoField(1,actor,"task")
                task.fields["done"]=TodoField(if(source)2 else 3,actor,source)
                if(source)task.fields["body"]=TodoField(14,actor,"内容")
                task.details["labels"]=TodoField((n%4+5).toLong(),actor,JSONArray().put("标签-$actor"))
            }
            state.rows.add(task)
        }
        state.validate()
        return state
    }

    private fun classicTasks(local: TodoState, incoming: TodoState) {
        fun combine(a: MutableMap<String,TodoField>,b:Map<String,TodoField>){
            for ((k,x) in b){
                val y=a[k]
                if (y==null || x.clock>y.clock || (x.clock==y.clock&&x.actor>y.actor)) a[k]=x.copyValue()
            }
        }
        val rows=local.rows.associateBy { it.id }
        for (s in incoming.rows) {
            val t=rows[s.id]
            if (t==null) local.rows.add(s.copyRow())
            else if (t.deleted || s.deleted) {
                t.deleted=true;t.fields.clear();t.details.clear()
            } else {
                combine(t.fields,s.fields);combine(t.details,s.details)
            }
        }
        local.clock=maxOf(local.clock,incoming.clock)
        local.rows.sortBy { it.id }
        local.validate()
    }

    @Test fun threePagesOfTasksAndMetadataMatchPriorRegistersAndDoNotAlias() {
        val a=tasks(false)
        val b=tasks(true)
        val expected=a.copy()
        classicTasks(expected,b)
        a.merge(b)
        assertEquals(expected.json().toString(),a.json().toString())
        val original=b.find("row_1")!!.details.getValue("labels").value as JSONArray
        original.put("later")
        assertEquals(listOf("标签-1"),TodoDetails.labels(a.find("row_1")!!))
        assertNull(a.find("row_11"))
        assertNull(a.find("row_14"))
    }

    @Test fun lateKindConflictCannotPartiallyApplyTheFirstPage() {
        val a=tasks(false)
        val b=tasks(true)
        val i=b.rows.indexOfFirst { it.id=="row_500" }
        b.rows[i]=TodoRow("row_500","mark").also {
            it.fields["title"]=TodoField(10,1,"同号冲突")
            it.fields["day"]=TodoField(11,1,"2026-12-15")
        }
        b.validate()
        val before=a.json().toString()
        assertEquals("todo_kind",runCatching {a.merge(b)}.exceptionOrNull()?.message)
        assertEquals(before,a.json().toString())
    }
}
