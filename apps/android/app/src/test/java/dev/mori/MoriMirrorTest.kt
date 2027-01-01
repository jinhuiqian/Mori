package dev.mori

import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import org.junit.Assert.*
import org.junit.Test

/** Runs against the host build of the same Rust JNI entry points as the APK. */
class MoriMirrorTest {
    @Test fun directBuffersAreTypeCheckedBeforeUse() {
        val control = MoriMirror.storage(MoriMirror.RATE)
        try {
            MoriMirror.clear(control)
            fail("mixed state accepted")
        } catch (_: IllegalArgumentException) {}
        assertEquals(0, MoriMirror.feedback(control, 200, 20.0))
    }

    @Test fun codecLimitsRoundTripThroughTheNativeBoundary() {
        val dimensions = MoriMirror.candidate(2, 0, 1440, 3200, 16, 16)
        assertEquals(864, (dimensions ushr 32).toInt())
        assertEquals(1920, dimensions.toInt())
        val plan = MoriMirror.rate(2, 864, 1920, 120, 89.7, 1_000_000, 20_000_000)
        assertEquals(90, (plan ushr 32).toInt())
        assertEquals(20_000_000, plan.toInt())
        val rate = VideoRateControl()
        repeat(3) { assertEquals(0, rate.feedback(181, 5.0)) }
        assertEquals(12_000_000, rate.feedback(181, 5.0))
        assertEquals(0, rate.evaluate(true, 32, 0, 24_000_000, 24_000_000))
        assertEquals(18_000_000, rate.evaluate(true, 32, 0, 24_000_000, 24_000_000))
    }

    @Test fun partialAudioPacketKeepsBothTimestampAndWireLength() {
        assertEquals(990_000L, MoriMirror.pcmTime(0, 480, 1_000_000_000, 1920, true))
        assertEquals(995_000L, MoriMirror.pcmTime(200, 0, 1_000_000_000, 960, false))
        val bytes = ByteArrayOutputStream()
        AudioPacketWriter(bytes).write(1, -1, byteArrayOf(1, 2, 3, 4, 5, 6), 4)
        val input = DataInputStream(bytes.toByteArray().inputStream())
        assertEquals(4, input.readInt())
        assertEquals(1, input.readInt())
        assertEquals(0L, input.readLong())
        assertEquals(0x01020304, input.readInt())
        assertEquals(-1, input.read())
    }

    @Test fun letterboxCoordinatesNeverTurnIntoTouchesAtScreenEdges() {
        assertTrue(MoriMirror.mapAxis(0.1, 100, 100, 200, 100).isNaN())
        assertTrue(MoriMirror.mapAxis(0.9, 100, 100, 200, 100).isNaN())
        assertTrue(MoriMirror.mapAxis(Double.NaN, 100, 100, 100, 100).isNaN())
        assertEquals(0.0, MoriMirror.mapAxis(0.25, 100, 100, 200, 100), 0.0)
        assertEquals(1.0, MoriMirror.mapAxis(0.75, 100, 100, 200, 100), 0.0)
        assertEquals(0.5, MoriMirror.mapAxis(0.5, 2800, 1260, 1920, 880), 1e-12)
    }

    @Test fun repeatedCaptureRevocationIsDeliveredAfterControlBacklog() {
        val queue = VideoSendQueue({})
        repeat(64) { queue.offer(VideoWirePacket(7, it.toLong(), byteArrayOf())) }
        queue.suspendCapture(1)
        queue.suspendCapture(2)
        repeat(64) { assertEquals(it.toLong(), queue.take()!!.pts) }
        val barrier = queue.take()!!
        assertEquals(8, barrier.kind)
        assertArrayEquals(byteArrayOf(2), barrier.bytes)
        assertNull(queue.poll())
        queue.close()
    }
}
