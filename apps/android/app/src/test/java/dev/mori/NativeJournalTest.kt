package dev.mori

import java.io.File
import java.io.IOException
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NativeJournalTest {
    @get:Rule val temp=TemporaryFolder()
    private val id="6af93eb4-6230-11ec-90d6-0242ac120003"
    private val wire=id.replace("-","")
    private val peer="C".repeat(64)
    private val hash="A1".repeat(32)
    private val name="行程 📷.jpg"
    private val incoming=IncomingJob(wire,peer,name,987,hash,"content://media/external/downloads/42",at=53)

    @Test fun existingOutgoingRoundTripsWithOptionalAndUnknownFields(){
        val base=temp.newFolder("文件")
        val file=File(File(base,"outgoing-transfers").apply{mkdir()},"$id.json")
        file.writeText(JSONObject().put("id",id).put("wire",wire).put("peer",peer)
            .put("name",name).put("size",987L).put("hash",hash).put("phase","queued")
            .put("future",42).toString())
        val old=OutgoingJob(id,wire,peer,name,987,hash,updated=0)
        assertEquals(old,MoriJournal.readOutgoing(base,id))
        val updated=old.copy(phase="failed",updated=719,error="连接中断",camera=true)
        MoriJournal.write(base,updated)
        assertEquals(updated,MoriJournal.readOutgoing(base,id))
        assertEquals(42,JSONObject(file.readText()).getInt("future"))
        assertNull(MoriJournal.readOutgoing(base,"../$id"))
        assertTrue(runCatching{MoriJournal.write(base,updated.copy(size=-1))}.exceptionOrNull() is IOException)
        assertEquals(updated,MoriJournal.readOutgoing(base,id))
    }

    @Test fun retryMovesOnlyTheMatchingPartialAndRecoversAfterAnInterruptedHandoff(){
  val base=temp.root
  val fresh="3".repeat(32)
  val oldKey="$peer-$wire"
  val key="$peer-$fresh"
  MoriJournal.write(base,incoming)
  fun adopt(h:String=hash,p:String=peer,n:String=name,s:Long=incoming.size)=
   IncomingJobs.adoptRetry(base,wire,fresh,p,n,s,h)
  assertFalse(adopt(h="B".repeat(64)))
  assertFalse(adopt(n="other.txt"))
  assertFalse(adopt(p="B".repeat(64)))
  assertFalse(adopt(s=900))
  assertEquals(incoming,MoriJournal.readIncoming(base,oldKey))
  assertNull(MoriJournal.readIncoming(base,key))
  assertTrue(adopt())
  assertEquals(incoming.copy(id=fresh),MoriJournal.readIncoming(base,key))
  assertNull(MoriJournal.readIncoming(base,oldKey))
  assertFalse(adopt())
  // A stop between creating the new journal and retiring the old one.
  MoriJournal.write(base,incoming)
  assertTrue(adopt())
  assertNull(MoriJournal.readIncoming(base,oldKey))
  MoriJournal.write(base,incoming)
  MoriJournal.write(base,incoming.copy(published=true))
  assertFalse(adopt())
  assertTrue(MoriJournal.readIncoming(base,oldKey)!!.published)
 }
 @Test fun publishedFileCannotBeOverwrittenOrRetiredByStaleWork(){
        val base=temp.root
        val key="$peer-$wire"
        MoriJournal.write(base,incoming)
        assertEquals(incoming,MoriJournal.readIncoming(base,key))
        assertNull(MoriJournal.readIncoming(base,"B".repeat(64)+"-$wire"))
        assertTrue(runCatching{MoriJournal.write(base,incoming.copy(uri="file:///other"))}.isFailure)
        val published=incoming.copy(published=true,at=90)
        MoriJournal.write(base,published)
        assertFalse(MoriJournal.retire(base,incoming))
        assertTrue(runCatching{MoriJournal.write(base,incoming)}.isFailure)
        assertEquals(published,MoriJournal.readIncoming(base,key))
        assertTrue(MoriJournal.retire(base,published))
        assertNull(MoriJournal.readIncoming(base,key))
        assertTrue(runCatching{MoriJournal.write(base,published)}.isFailure)
    }

    @Test fun originalCanBeRecoveredAfterAnInterruptedIndexCommit(){
        val base=temp.newFolder("files")
        val cache=temp.newFolder("cache")
        val staged=File(cache,"camera.jpg").apply{writeText("sample")}
        MoriOriginals.retain(base,cache,staged,id,name,staged.length())
        assertFalse(staged.exists())
        val found=mutableListOf<SentFile>()
        MoriOriginals.recover(base,found)
        val row=found.single()
        assertEquals(id,row.id)
        assertEquals(6L,row.size)
        assertEquals(name,row.original)
        assertEquals("sample",MoriOriginals.lookup(base,id,name)?.readText())
        MoriOriginals.recover(base,found)
        assertEquals(1,found.size)
        staged.writeText("replacement")
        assertThrows(IOException::class.java){MoriOriginals.retain(base,cache,staged,id,name,staged.length())}
        assertEquals("sample",MoriOriginals.lookup(base,id,name)?.readText())
        assertTrue(staged.exists())
    }

    @Test fun onlyOneCompleteFileFromPrivateStagingCanBeRecovered(){
        val base=temp.newFolder("files")
        val cache=temp.newFolder("cache")
        val other=temp.newFile("outside")
        val staged=File(cache,"sample").apply{writeText("a")}
        assertThrows(IOException::class.java){MoriOriginals.retain(base,cache,other,id,name,other.length())}
        assertThrows(IOException::class.java){MoriOriginals.retain(base,cache,staged,id,name,99)}
        assertThrows(IOException::class.java){MoriOriginals.retain(base,cache,staged,id,"../x",1)}
        assertTrue(staged.exists() && other.exists())
        MoriOriginals.retain(base,cache,staged,id,name,1)
        assertNull(MoriOriginals.lookup(base,id,"../x"))
        File(base,"sent-originals/$id/extra").writeText("b")
        val found=mutableListOf<SentFile>()
        MoriOriginals.recover(base,found)
        assertTrue(found.isEmpty())
    }

    @Test fun malformedRecordStaysIntact(){
        val file=File(temp.newFolder("incoming-transfers"),"$peer-$wire.json")
        file.writeText("{")
        assertNull(MoriJournal.readIncoming(temp.root,"$peer-$wire"))
        assertTrue(runCatching{MoriJournal.write(temp.root,incoming)}.exceptionOrNull() is IOException)
        assertEquals("{",file.readText())
    }
}
