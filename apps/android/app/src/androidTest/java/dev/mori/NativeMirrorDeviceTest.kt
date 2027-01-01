package dev.mori

import androidx.test.ext.junit.runners.AndroidJUnit4
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.nio.ByteBuffer
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

/** Offline device test. No grants, real projection, account or network. */
@RunWith(AndroidJUnit4::class)
class NativeMirrorDeviceTest {
    @Test fun packagedJniStreamsAndRevokesOneSyntheticSession() {
        val queue = VideoSendQueue({ fail("unexpected key request") })
        val cadence = VideoCadence()
        val source = ByteBuffer.allocateDirect(1500)
        val sink = ByteArrayOutputStream()
        val writer = VideoPacketWriter(sink)
        repeat(180) { n ->
            val kind = if (n % 60 == 0) 4 else 3
            val pts = (n + 1) * 16667L
            source.clear()
            source.putInt(n)
            source.flip()
            assertTrue(queue.offer(queue.copyFrame(kind, pts, source, source.remaining())))
            cadence.frame(pts, pts + 5000)
            val frame = queue.take()!!
            try { writer.write(frame) } finally { queue.release(frame) }
        }
        assertEquals(16L, cadence.source.p95())
        assertEquals(1, queue.highWater)
        val input = DataInputStream(sink.toByteArray().inputStream())
        repeat(180) { n ->
            assertEquals(4, input.readInt())
            assertEquals(if (n % 60 == 0) 4 else 3, input.readInt())
            assertEquals((n + 1) * 16667L, input.readLong())
            assertEquals(n, input.readInt())
        }
        assertEquals(-1, input.read())
        queue.offer(VideoWirePacket(4, 100, ByteArray(78)))
        queue.suspendCapture(2)
        assertEquals(8, queue.take()!!.kind)
        assertNull(queue.poll())
        queue.close()
    }
}
