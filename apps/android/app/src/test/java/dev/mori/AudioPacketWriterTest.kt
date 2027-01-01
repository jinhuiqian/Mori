package dev.mori

import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import org.junit.Assert.*
import org.junit.Test

class AudioPacketWriterTest {
    private class Wire : ByteArrayOutputStream() {
        var writes = 0
        var flushes = 0
        override fun write(bytes: ByteArray, offset: Int, length: Int) { writes++; super.write(bytes, offset, length) }
        override fun flush() { flushes++ }
    }
    @Test fun oneSecondOfPcmUsesOneWritePerPacketWithoutChangingWireBytes() {
        val oldWire = Wire(); val old = DataOutputStream(oldWire)
        val wire = Wire(); val writer = AudioPacketWriter(wire)
        val pcm = ByteArray(1920) { (it % 251).toByte() }
        repeat(100) { index ->
            val pts = 1000000L + index * 10000L
            old.writeInt(pcm.size); old.writeInt(1); old.writeLong(pts); old.write(pcm); old.flush()
            writer.write(1, pts, pcm)
        }
        assertArrayEquals(oldWire.toByteArray(), wire.toByteArray())
        assertEquals(400, oldWire.writes); assertEquals(100, wire.writes); assertEquals(100, wire.flushes)
        println("audio packetization: 100 x 10ms PCM; transport writes ${oldWire.writes} -> ${wire.writes}; byte-identical")
    }
    @Test fun statusFlushesImmediatelyBeforePcmAndKeepsBigEndianHeader() {
        val wire = Wire(); val writer = AudioPacketWriter(wire)
        val state = "{\"state\":\"capturing\"}".toByteArray()
        writer.write(0, 0, state); assertEquals(1, wire.writes)
        writer.write(1, 1234567, byteArrayOf(1, 2, 3, 4))
        val reader = DataInputStream(wire.toByteArray().inputStream())
        assertEquals(state.size, reader.readInt()); assertEquals(0, reader.readInt()); assertEquals(0L, reader.readLong())
        val body = ByteArray(state.size); reader.readFully(body); assertArrayEquals(state, body)
        assertEquals(4, reader.readInt()); assertEquals(1, reader.readInt()); assertEquals(1234567L, reader.readLong())
        assertEquals(0x01020304, reader.readInt()); assertEquals(-1, reader.read()); assertEquals(2, wire.flushes)
    }
    @Test fun oversizedOrUnalignedPacketsNeverReachTransport() {
        val wire = Wire(); val writer = AudioPacketWriter(wire)
        for ((kind, size) in listOf(0 to 257, 1 to 3844, 1 to 3, 2 to 4, 1 to 0)) {
            try { writer.write(kind, 0, ByteArray(size)); fail("invalid audio packet accepted") }
            catch (_: IllegalArgumentException) {}
        }
        assertEquals(0, wire.writes)
    }
}
