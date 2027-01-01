package dev.mori

import java.util.Random
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

// Decode only in tests so existing ordering assertions exercise the exact
// frame sent to the wire, including its delimiter and UTF-8 encoding.
internal fun CompanionOutbox.poll(timeoutMs:Long):JSONObject?{
    val out=java.io.ByteArrayOutputStream()
    (pollFrame(timeoutMs)?:return null).writeTo(out)
    val text=out.toString("UTF-8")
    check(text.endsWith('\n') && text.count{it=='\n'}==1)
    return JSONObject(text)
}

class NativeOutboxTest {
    @Test fun frozenFrameKeepsItsOriginalPermissionAndBytes(){
        val queue=CompanionOutbox {fail("unexpected overflow")}
        val packet=JSONObject().put("kind","clipboard").put("text","测试 😀\n第二行").put("pasteEpoch",51L)
        val expected=(packet.toString()+"\n").toByteArray(Charsets.UTF_8)
        assertTrue(queue.offer(packet))
        packet.put("text","later").put("pasteEpoch",52L)
        val frame=checkNotNull(queue.pollFrame(0))
        assertTrue(frame.clipboard)
        assertEquals(51L,frame.pasteEpoch)
        val out=java.io.ByteArrayOutputStream()
        frame.writeTo(out)
        assertArrayEquals(expected,out.toByteArray())
        assertTrue(queue.offer(packet.put("kind","clipboard_ack")))
        assertFalse(checkNotNull(queue.pollFrame(0)).clipboard)
    }
    private fun packet(kind: String, id: Int) = JSONObject().put("kind", kind).put("id", id)

    @Test fun cancellationReleasesBothTheFirstAndLastSlots() {
        var overflow=0
        val q=CompanionOutbox { overflow++ }
        repeat(64) { index ->
            val same=index==0 || index==63
            assertTrue(q.offer(packet("library_request",if(same)999 else index)))
        }
        assertTrue(q.offer(packet("library_cancel",999)))
        assertEquals(62,q.size())
        assertEquals(0,overflow)
        for (i in 1..62) assertEquals(i,q.poll(0)!!.getInt("id"))
        assertNull(q.poll(0))
        q.close()
    }

    @Test fun mutableMessagesAreSnapshottedAndRegularTrafficCannotStarve() {
        val q=CompanionOutbox { fail("overflow") }
        val data=packet("library_result",77)
        q.offer(data);data.put("id",88)
        repeat(6){q.offer(packet("codex_ack",it))}
        repeat(4){assertEquals(it,q.poll(0)!!.getInt("id"))}
        assertEquals(77,q.poll(0)!!.getInt("id"))
        for(i in 4..5)assertEquals(i,q.poll(0)!!.getInt("id"))
        q.close()
    }

    @Test fun randomizedOperationsMatchThePriorAndroidQueues() {
        val random=Random(4915)
        val urgent=ArrayDeque<Pair<String,Int>>()
        val normal=ArrayDeque<Pair<String,Int>>()
        val latest=linkedMapOf<String,Int>()
        val snapshots=listOf("clipboard","library_changed","library_watch","ping","pong")
        val receipts=listOf("clipboard_ack","library_invalidated","library_cancel","codex_ack")
        val kinds=snapshots+receipts+listOf("library_result","library_request","codex_notice","other")
        var burst=0
        var overflow=0
        var rejected=0
        val q=CompanionOutbox { overflow++ }
        fun next() {
            val expected = when {
                normal.isNotEmpty() && burst>=4 -> { burst=0;normal.removeFirst() }
                urgent.isNotEmpty() -> { burst++;urgent.removeFirst() }
                latest.containsKey("clipboard") -> { burst++;"clipboard" to latest.remove("clipboard")!! }
                normal.isNotEmpty() -> { burst=0;normal.removeFirst() }
                latest.isNotEmpty() -> latest.keys.first().let { it to latest.remove(it)!! }
                else -> null
            }
            val actual=q.poll(0)
            assertEquals(expected,actual?.let { it.getString("kind") to it.getInt("id") })
        }
        repeat(1800) {
            when(random.nextInt(12)){
                0 -> { q.removeClipboard();latest.remove("clipboard") }
                in 1..4 -> next()
                else -> {
                    val kind=kinds[random.nextInt(kinds.size)]
                    val id=random.nextInt(5)
                    val accepted=when{
                        kind=="library_cancel"&&normal.removeAll{it.first=="library_request"&&it.second==id}->true
                        kind in snapshots->{latest[kind]=id;true}
                        urgent.size+normal.size>=64->{rejected++;false}
                        kind in receipts->{urgent.addLast(kind to id);true}
                        else->{normal.addLast(kind to id);true}
                    }
                    assertEquals(accepted,q.offer(packet(kind,id)))
                }
            }
            assertEquals(urgent.size+normal.size+latest.size,q.size())
            assertEquals(rejected,overflow)
        }
        while(q.size()>0) next()
        assertTrue(normal.isEmpty()&&urgent.isEmpty()&&latest.isEmpty())
        q.close()
    }
}
