package dev.mori

import org.junit.Assert.*
import org.junit.Test
import org.json.JSONObject

class LiveClipboardTest {
    @Test fun peerPermissionDoesNotEnableDesktopPasteOrReplayAnOlderChoice() {
        val legacy=JSONObject().put("clipboardVersion",2)
        assertNull(LivePaste.negotiated(legacy,true))
        val ready=legacy.put("pasteControl",1).put("pasteEpoch",4).put("pasteActive",false)
        val start=checkNotNull(LivePaste.negotiated(ready,true))
        fun state(rev:Long,epoch:Long,on:Boolean)=JSONObject().put("revision",rev)
            .put("pasteEpoch",epoch).put("active",on)
        assertFalse(start.accepts(4))
        val enabled=start.observe(state(0,11,true))
        assertTrue(enabled.accepts(11))
        val paused=enabled.change(false)
        assertFalse(paused.accepts(11))
        assertFalse(paused.observe(state(1,12,true)).active)
        val again=paused.change(true)
        assertFalse(again.active)
        assertSame(again,again.observe(state(1,16,true)))
        val next=again.observe(state(2,17,false)).observe(state(2,23,true))
        assertTrue(next.accepts(23))
        assertFalse(next.accepts(11))
        assertSame(next,next.observe(state(2,17,false)))
        val control=CompanionOutbox {fail("unexpected overflow")}
        assertTrue(control.offer(again.message()))
        val command=checkNotNull(control.poll(50))
        assertEquals(2L,command.getLong("revision"))
        assertTrue(command.getBoolean("enabled"))
        assertEquals("paste_permission",command.getString("kind"))
        control.close()
    }
    @Test fun permissionResetRetiresPendingTextAndUsesFreshClocks() {
        val delivery=ClipboardDelivery(0)
        val prior=delivery.local("previous",0,0,7)
        assertEquals(7L,prior.epoch)
        delivery.resetScope()
        assertNull(delivery.due(150).first)
        assertFalse(delivery.acknowledge(prior.id,"applied"))
        assertEquals("apply",delivery.receive("new",1))
        assertTrue(delivery.current("new",1))
    }
    @Test fun acknowledgementCannotCrossANewerLocalCopyOrARemoteWinner() {
        val phone = ClipboardDelivery(0)
        val first = phone.local("one", 10, 110)
        val second = phone.local("two", 11, 111)
        assertFalse(phone.acknowledge(first.id, "applied"))
        assertEquals(second, phone.due(11).first)
        assertEquals("apply", phone.receive("pc", second.seq))
        assertFalse(phone.hasPending())
        assertFalse(phone.acknowledge(second.id, "applied"))
        assertFalse(phone.applied("different-id", second.seq))
        assertEquals("superseded", phone.receive("another", second.seq))
        assertEquals("apply", phone.receive("pc", second.seq))
        assertTrue(phone.current("pc", second.seq))
        assertTrue(phone.applied("pc", second.seq))
        assertEquals("applied", phone.receive("pc", second.seq))
        phone.clear()
        assertFalse(phone.current("pc", second.seq))
        assertEquals(second.seq + 2, phone.legacySequence())
    }

    @Test fun retryDeadlineFollowsReplacementExpiryAndAck() {
        val q = ClipboardDelivery(0)
        assertNull(q.retryDelayMs(0))
        q.local("first", 100, 0)
        q.due(100)
        q.due(400)
        assertEquals(599L, q.retryDelayMs(401))
        val replacement = q.local("second", 401, 1)
        assertEquals(0L, q.retryDelayMs(401))
        q.due(401)
        assertEquals(300L, q.retryDelayMs(401))
        q.acknowledge(replacement.id, "applied")
        assertNull(q.retryDelayMs(402))
        q.local("late", 500, 2)
        q.due(6490)
        assertEquals(10L, q.retryDelayMs(6490))
        assertEquals("late", q.due(6500).second)
        assertNull(q.retryDelayMs(6500))
    }

    @Test fun retryAndExpiryBoundariesAreIdenticalOnBothDevices() {
        for (actor in 0..1) {
            val q = ClipboardDelivery(actor)
            val packet = q.local("transient", 100, 3000)
            for (t in listOf(0L, 300L, 900L, 2100L, 3700L)) {
                assertNull(q.due(t + 99).first)
                assertEquals(packet, q.due(t + 100).first)
                assertFalse(q.acknowledge(packet.id, "busy"))
            }
            assertEquals("", q.due(5399).second)
            assertEquals("transient", q.due(5400).second)
            assertEquals("", q.due(6100).second)
            assertFalse(q.hasPending())
            val next = q.local("new", 6000, 9000)
            assertFalse(q.acknowledge(next.id, "disabled"))
            assertFalse(q.hasPending())
        }
    }

    @Test fun invalidSequencesDoNotMoveTheClock() {
        val phone = ClipboardDelivery(0)
        for (value in listOf(Long.MIN_VALUE, -1L, 0L, 1_000_000_000_001L, Long.MAX_VALUE)) {
            assertEquals("invalid", phone.receive("pc", value))
            assertEquals(1L, phone.legacySequence())
        }
        assertEquals("apply", phone.receive("pc", 1_000_000_000_000L))
        assertEquals(1_000_000_000_001L, phone.local("local", 10, 10).seq)
    }
}
