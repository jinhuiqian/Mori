package dev.mori

import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.File
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NativeUpdateTest {
    @get:Rule val files=TemporaryFolder()
    private val m=UpdateManifest("dev.mori",18,"1.2-qa","AB".repeat(32),153221)

    @Test fun invalidOrOlderOffersDoNotDisplaceVerifiedUpdate(){
        val ready=UpdateState(m,ready=true)
        assertEquals(0,MoriUpdates.decision(12,ready,null))
        assertEquals(0,MoriUpdates.decision(12,ready,m.copy(versionCode=17)))
        assertEquals(0,MoriUpdates.decision(12,ready,m.copy(sha256="CD".repeat(32))))
        assertEquals(4,MoriUpdates.decision(12,ready,m))
        assertEquals(3,MoriUpdates.decision(12,ready,m.copy(versionCode=19)))
        assertEquals(2,MoriUpdates.decision(18,ready,m))
        assertEquals(0,MoriUpdates.decision(12,ready.copy(downloading=true),m.copy(versionCode=19)))
    }

    @Test fun downloadReadsOnlyItsPayloadAndNeverReportsVerified(){
        val data=ByteArray(m.sizeBytes.toInt()){it.toByte()}
        val input=(data+byteArrayOf(9)).inputStream()
        val out=ByteArrayOutputStream()
        val progress=mutableListOf<Int>()
        MoriStream.download(input,out,m.sizeBytes,{}){progress.add(it)}
        assertArrayEquals(data,out.toByteArray())
        assertEquals(9,input.read())
        assertEquals(99,progress.last())
        assertTrue(progress.zipWithNext().all{it.first<it.second})
        assertThrows(EOFException::class.java){
            MoriStream.download(data.inputStream(),out,m.sizeBytes+1,{}){}
        }
    }

    @Test fun priorPackageSurvivesInterruptedReplacementAndFailedCommit(){
        val root=files.root
        val staged=MoriUpdates.prepare(root)
        val dir=staged.parentFile!!
        val prior=ByteArray(m.sizeBytes.toInt()){13}
        staged.writeBytes(prior)
        MoriUpdates.commit(root,m,12)
        val apk=File(dir,"latest.apk")
        assertEquals(m,MoriUpdates.read(root))
        // Simulate an exit after moving in the candidate, before metadata publication.
        File(dir,"latest.json.new").writeText("in progress")
        assertTrue(apk.renameTo(File(dir,"previous.apk")))
        apk.writeText("incomplete")
        assertEquals(m,MoriUpdates.read(root))
        assertArrayEquals(prior,apk.readBytes())
        val next=m.copy(versionCode=19,sha256="CD".repeat(32))
        MoriUpdates.prepare(root).writeBytes(byteArrayOf(0))
        assertThrows(BridgeFailure::class.java){MoriUpdates.commit(root,next,12)}
        assertEquals(m,MoriUpdates.read(root))
        staged.writeBytes(ByteArray(next.sizeBytes.toInt()){17})
        MoriUpdates.commit(root,next,12)
        MoriUpdates.cleanup(root,18)
        assertEquals(next,MoriUpdates.read(root))
        MoriUpdates.cleanup(root,19)
        assertNull(MoriUpdates.read(root))
        assertFalse(apk.exists())
    }
}
