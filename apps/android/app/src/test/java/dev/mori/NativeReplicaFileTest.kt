package dev.mori

import java.io.File
import java.io.IOException
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NativeReplicaFileTest {
    @get:Rule val temp=TemporaryFolder()
    private val peer="01ab".repeat(16)
    private val other="F".repeat(64)

    @Test fun legacyBackupAndNewSnapshotsAreIsolatedByDeviceAndKind(){
        val base=temp.newFolder("互联")
        val folder=File(base,"todo/$peer").apply{mkdirs()}
        val primary=File(folder,"state.bin").apply{writeText("interrupted")}
        val backup=File(folder,"state.bin.bak").apply{writeText("committed")}
        File(folder,"state.bin.new").writeText("uncommitted")
        val todo=MoriReplicaFile(base,peer,false)
        assertArrayEquals("committed".toByteArray(),todo.read())
        assertEquals("interrupted",primary.readText())
        assertTrue(backup.exists())
        val payload=ByteArray(150213){(it*31).toByte()}
        todo.write(payload)
        assertEquals(payload.size.toLong(),todo.bytes)
        assertArrayEquals(payload,primary.readBytes())
        assertFalse(backup.exists())
        assertArrayEquals(payload,MoriReplicaFile(base,peer,false).read())
        assertNull(MoriReplicaFile(base,other,false).read())
        val history=MoriReplicaFile(base,peer,true)
        assertNull(history.read())
        history.write("one".toByteArray())
        history.write("second".toByteArray())
        assertEquals("second",File(base,"clipboard-history/$peer.bin").readText())
        assertArrayEquals(payload,todo.read())
    }

    @Test fun staleOrInvalidStoreCannotReplaceAnotherCommit(){
        val base=temp.root
        val a=MoriReplicaFile(base,peer,true)
        val b=MoriReplicaFile(base,peer,true)
        assertNull(a.read())
        a.write(byteArrayOf(1))
        assertArrayEquals(byteArrayOf(1),b.read())
        a.write(byteArrayOf(2,3))
        assertThrows(IOException::class.java){b.write(byteArrayOf(4))}
        assertThrows(IOException::class.java){a.write(ByteArray(0))}
        assertThrows(IOException::class.java){MoriReplicaFile(base,"../$peer",true).read()}
        assertArrayEquals(byteArrayOf(2,3),b.read())
        val legacy=File(base,"clipboard-history/$other.bin").apply{createNewFile()}
        val broken=MoriReplicaFile(base,other,true)
        assertThrows(IOException::class.java){broken.read()}
        assertThrows(IOException::class.java){broken.write(byteArrayOf(7))}
        assertEquals(0L,legacy.length())
    }

    @Test fun returningToLiveWorkspaceReusesExactlyOneStore(){
        val stores=PeerStores<Any>()
        val a=stores.get(peer){Any()}
        stores.release()
        assertNotSame(a,stores.get(other){Any()})
        assertSame(a,stores.get(peer){error("duplicate writer")})
        assertThrows(IllegalArgumentException::class.java){stores.get("../x"){Any()}}
    }
}
