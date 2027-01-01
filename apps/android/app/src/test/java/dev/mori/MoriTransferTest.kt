package dev.mori

import java.io.IOException
import java.net.ConnectException
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class MoriTransferTest {
    private val digest = "A".repeat(64)
    private val id = "1".repeat(32)
    private val a = "A".repeat(64)
    private val b = "B".repeat(64)
    private val reserve = 64L * 1024 * 1024

    private fun ready(offset: Long, prefix: String = "match") = JSONObject()
        .put("ok", true).put("reason", "file_ready").put("resume", 1)
        .put("offset", offset).put("prefixSha256", prefix)

    private fun header(size: Long, offset: Long) = JSONObject()
        .put("ok", true).put("reason", "file_download")
        .put("size", size).put("offset", offset).put("sha256", digest)

    private fun receipt(size: Long) = JSONObject()
        .put("ok", true).put("reason", "file_saved")
        .put("sha256", digest).put("size", size)

    private fun rejects(code: String, action: () -> Unit) {
        val cause = runCatching(action).exceptionOrNull()
        assertEquals(code, (cause as? BridgeFailure)?.code)
    }

    @Test fun cancelOnlyAcceptsAnExactLateCommitReceipt(){
        val job=OutgoingJob(id,id,a,"模拟表格.xlsx",21,digest)
        assertTrue(job.savedBeforeCancellation(receipt(21)))
        assertFalse(job.savedBeforeCancellation(receipt(22)))
        assertFalse(job.savedBeforeCancellation(receipt(21).put("sha256",b)))
        assertFalse(job.savedBeforeCancellation(JSONObject().put("ok",true).put("reason","file_saved")))
        assertFalse(job.savedBeforeCancellation(receipt(21).put("reason","file_cancelled")))
    }
    @Test fun identicalWireIdAndHashDoNotConfirmAnotherComputersTransfer() {
        val saved = ReceivedFile(id,"copy.txt","content://media/example",digest,12,peer=a)
        for (row in listOf(saved, saved.copy(deleted=true))) {
            val rows = listOf(row)
            assertEquals(1, rows.receiptStatus(id, digest, a))
            assertEquals(MoriTransfer.OTHER_COMPUTER, rows.receiptStatus(id, digest, b))
            assertEquals(0, rows.receiptStatus(id, "unrelated", a))
            assertEquals(0, rows.receiptStatus("new", digest, b))
        }
        val old = listOf(saved.copy(peer=""))
        assertEquals(1, old.receiptStatus(id, digest, a))
        assertEquals(1, old.receiptStatus(id, digest, b))
    }

    @Test fun committedDownloadWinsALateCancellationEvenAfterLocalCleanup(){
        val file=ReceivedFile(id,"下载.pdf","content://media/sample",digest,4096,peer=a)
        for(copy in listOf(file,file.copy(deleted=true),file.copy(peer=""))){
            val saved=listOf(copy)
            assertEquals(ReceiveCancel.SAVED,saved.resolveCancel(id,a,digest,null,null,null))
            assertEquals(ReceiveCancel.SAVED,saved.resolveCancel(id,a,null,null,null,null))
            assertEquals(ReceiveCancel.DEFER,saved.resolveCancel(id,a,b,null,null,null))
        }
        assertEquals(ReceiveCancel.DEFER,listOf(file).resolveCancel(id,b,digest,null,null,null))
    }

    @Test fun unresolvedPublicationAndMismatchedAttemptsAreNeverDiscarded(){
        val list=emptyList<ReceivedFile>()
        val partial=IncomingJob(id,a,"下载.pdf",4096,digest,"content://media/sample")
        assertEquals(ReceiveCancel.CANCEL,list.resolveCancel(id,a,digest,partial,digest,null))
        assertEquals(ReceiveCancel.CANCEL,list.resolveCancel(id,a,digest,null,null,null))
        assertEquals(ReceiveCancel.DEFER,list.resolveCancel(id,a,digest,partial.copy(published=true),null,null))
        assertEquals(ReceiveCancel.DEFER,list.resolveCancel(id,a,digest,partial.copy(peer=b),null,null))
        assertEquals(ReceiveCancel.DEFER,list.resolveCancel(id,a,digest,partial.copy(hash=b),null,null))
        assertEquals(ReceiveCancel.DEFER,list.resolveCancel(id,a,digest,null,b,null))
        assertEquals(ReceiveCancel.DEFER,list.resolveCancel(id,a,digest,null,null,b))
    }

    @Test fun anEarlyCancellationOnlyMatchesTheFailedAttemptFromTheSameComputer(){
  val old=ReceiveFailure(id,a,"报告 (1).pdf",digest,8192,"file_space",at=1)
  assertTrue(old.belongsTo(a,old.name,8192,digest))
  assertFalse(old.belongsTo(b,old.name,8192,digest))
  assertFalse(old.belongsTo(a,"报告.pdf",8192,digest))
  assertFalse(old.belongsTo(a,old.name,8191,digest))
  assertFalse(old.belongsTo(a,old.name,8192,"3".repeat(64)))
 }
 @Test fun percentageUpdatesOnlyAffectTheFooterUntilTheStateChanges(){
  val busy=FileTransferState("正在发送",2,true,"a.pdf",eventId=1,transferId=id)
  assertEquals(busy.listState(),busy.copy(eventId=2,progress=79).listState())
  assertNotEquals(busy.listState(),busy.copy(transferId="next").listState())
  assertNotEquals(busy.listState(),busy.copy(awaitingReceipt=true).listState())
  assertEquals(3L,busy.copy(busy=false,eventId=3).listState().eventId)
 }
    @Test fun confirmationGivesOtherFilesATurnWhenTheFirstEightKeepFailing(){
        val items=(0 until 13).map{n->ReceivedFile("file-$n","f$n","uri-$n",digest,12,
            peer=if(n==12)b else a,confirmed=false)}
        val due=ReceiptRotation()
        due.replace(items)
        val first=due.take(a,10,null,null)
        assertEquals(items.take(8),first)
        first.forEach{due.failed(it.peer,it.id,10)}
        val rest=due.take(a,11,"file-9","file-10")
        assertEquals(listOf("file-8","file-11"),rest.map{it.id})
        val current=items.map{row->if(row.id=="file-8")row.copy(deleted=true)else row}
        val saved=current.acknowledge(a,rest.associate{it.id to it.hash})
        assertTrue(saved[8].deleted&&saved[8].confirmed&&saved[11].confirmed)
        assertSame(saved,saved.acknowledge(a,mapOf("file-8" to digest,"file-12" to digest,"file-4" to b)))
        due.replace(saved)
        assertTrue(due.take(a,14_999,"file-9","file-10").isEmpty())
        assertEquals(8,due.take(a,15_010,"file-9","file-10").size)
        assertEquals(listOf(items.last()),due.take(b,15_011,null,null))
    }
    @Test fun failedReceiptsRotateEvenAfterBackoffExpires(){
        val jobs=(1..19).map{ReceivedFile("id-$it","test","uri",digest,1,peer=a,confirmed=false)}
        val due=ReceiptRotation()
        due.replace(jobs)
        val seen=mutableSetOf<String>()
        for(i in 0L..2L){
            val time=i*60_000
            due.take(a,time,null,null).forEach{seen.add(it.id);due.failed(a,it.id,time)}
        }
        assertEquals(19,seen.size)
        due.replace(jobs.map{it.copy(confirmed=true)})
        assertTrue(due.take(a,1_000_000,null,null).isEmpty())
    }
    @Test fun cancellationReceiptsCoalescePerComputerButRecoverAfterLoss() {
  val replies=CancellationReceipts()
  assertTrue(replies.begin(a,id,100))
  assertFalse(replies.begin(a,id,101))
  assertTrue(replies.begin(b,id,101))
  replies.finish(a,id,120,false)
  assertTrue(replies.begin(a,id,121))
  replies.finish(a,id,122,true)
  assertFalse(replies.begin(a,id,8_000))
  assertTrue(replies.begin(a,id,60_123))
  assertFalse(replies.begin(b,id,60_123))
  assertTrue(acceptWaitingOffer(true,false,1,2,2))
  assertFalse(acceptWaitingOffer(true,false,1,1,1))
  assertFalse(acceptWaitingOffer(false,true,1,1,2))
  assertTrue(acceptWaitingOffer(false,false,1,1,1))
 }
 @Test fun cancelledOwnerSurvivesReloadAndLegacyIdStillBlocks() {
        val first = CancelledReceives()
        val scope = first.add(id, a)
        assertTrue(first.contains(id, a))
        assertFalse(first.contains(id, b))
        val restored = CancelledReceives()
        restored.load(setOf(id, "legacy")) { if (it == id) scope else null }
        assertTrue(restored.contains(id, a))
        assertFalse(restored.contains(id, b))
        assertTrue(restored.contains("legacy", b))
        assertTrue(restored.contains("legacy", a))
        assertEquals(setOf(a,b), restored.add(id, b))
        assertTrue(restored.contains(id, b))
    }

    @Test fun duplicateSavedReplySkipsBytesButIsCheckedAndConsumedOnce() {
        val duplicate = TransferFlow(12)
        duplicate.receipt(receipt(12), digest)
        rejects("FILE_RECEIPT") { duplicate.receipt(receipt(12), digest) }
        rejects("FILE_RECEIPT") { TransferFlow(12).receipt(receipt(10), digest) }
        rejects("FILE_RECEIPT") { TransferFlow(12).receipt(receipt(12), "invalid") }
        rejects("FILE_RECEIPT") { TransferFlow(12).receipt(receipt(12).put("ok", false), digest) }
    }

    @Test fun prefixMismatchRestartsExactlyOnceAndNeverSkipsUnverifiedBytes() {
        val flow = TransferFlow(4096)
        assertFalse(flow.ready(ready(300)) { "wrong" })
        assertTrue(flow.restart)
        assertEquals(0L, flow.offset)
        assertEquals(4096L, flow.remaining)
        rejects("FILE_HASH") { flow.ready(ready(301)) { "wrong" } }
        for (range in listOf(-1L, 4097L)) {
            rejects("FILE_FAILED") { TransferFlow(4096).ready(ready(range)) { error("must not read") } }
        }
    }

    @Test fun uploadTracksBytesSeparatelyFromVerifiedReceipt() {
        val flow = TransferFlow(100)
        assertTrue(flow.ready(ready(20)) { assertEquals(20L,it); "match" })
        assertNull(flow.record(10,150))
        assertEquals(40,flow.record(10,151))
        assertEquals(100,flow.record(60,302))
        assertFalse(flow.ambiguousLegacyFailure(IOException()))
        flow.flushed()
        flow.receipt(receipt(100),digest)
        val empty = TransferFlow(0)
        assertTrue(empty.ready(ready(0)) { "match" })
        assertEquals(0L,empty.remaining)
        empty.flushed()
        empty.receipt(receipt(0),digest)
    }

    @Test fun partialOrGrowingCopiesCannotClaimCompletion() {
        val partial = TransferFlow(10)
        assertTrue(partial.ready(ready(0)) { "match" })
        partial.record(9, 200)
        rejects("FILE_CHANGED") { partial.flushed() }
        val grown = TransferFlow(10)
        assertTrue(grown.ready(ready(6)) { "match" })
        rejects("FILE_CHANGED") { grown.record(5, 200) }
    }

    @Test fun legacyReceiverHasNoResumeAndLostReceiptIsNotAutoRetried() {
        val flow = TransferFlow(23)
        assertFalse(flow.ambiguousLegacyFailure(IOException()))
        val old = ready(17).apply { remove("resume") }
        assertTrue(flow.ready(old) { error("legacy reply must not verify prefix") })
        assertEquals(0L, flow.offset)
        assertEquals(23L, flow.remaining)
        flow.record(23,160);flow.flushed()
        assertTrue(flow.ambiguousLegacyFailure(IOException()))
        assertTrue(flow.ambiguousLegacyFailure(BridgeFailure("PC_CLOSED","closed")))
        assertFalse(flow.ambiguousLegacyFailure(BridgeFailure("FILE_HASH","hash")))
        flow.receipt(receipt(23),digest)
        assertTrue(flow.ambiguousLegacyFailure(IOException("shutdown")))
        assertEquals(MoriTransfer.RETRY_LINK,MoriTransfer.failure(ConnectException()))
        assertEquals(MoriTransfer.RETRY_JOB,MoriTransfer.failure(IOException()))
        assertEquals(MoriTransfer.CANCELLED,MoriTransfer.failure(BridgeFailure("FILE_CANCELLED","cancel")))
        assertEquals(0,MoriTransfer.failure(BridgeFailure("FILE_LEGACY","check")))
    }

    @Test fun legacySenderRestartsWhileModernSenderMustMatchOffsetAndDigest() {
        val legacy = TransferFlow(100)
        assertTrue(legacy.fetch(false,42))
        assertEquals(0L,legacy.offset)
        assertTrue(legacy.download(header(100,0).apply { remove("offset") }, digest))
        for (invalid in listOf(-1L,101L)) {
            val flow = TransferFlow(100)
            assertTrue(flow.fetch(true,invalid))
            assertEquals(0L,flow.offset)
        }
        val bad = TransferFlow(100)
        assertFalse(bad.fetch(true,42))
        rejects("FILE_STATE") { bad.download(header(100,41),digest) }
        val mismatched = TransferFlow(100)
        assertFalse(mismatched.fetch(true,42))
        rejects("FILE_STATE") { mismatched.download(header(100,42),"different") }
        for (reason in listOf("file_prefix","file_offset")) {
            val retry = TransferFlow(100)
            assertFalse(retry.fetch(true,42))
            assertFalse(retry.download(JSONObject().put("ok",false).put("reason",reason),digest))
        }
    }

    @Test fun restoringAPartialDownloadChecksSpaceAndOwnerBeforePublication() {
        fun download(): TransferFlow = TransferFlow(100).apply {
            assertFalse(fetch(true,40))
            rejects("file_space") { checkSpace(reserve+59) }
            checkSpace(reserve+60)
            assertEquals(40,initialProgress())
            assertTrue(download(header(100,40),digest))
            assertNull(record(20,200))
            assertEquals(100,record(40,201))
            flushed()
        }
        assertTrue(download().verified(true,true))
        assertFalse(download().verified(false,true))
        rejects("PAIR_CHANGED") { download().verified(true,false) }
    }

    @Test fun companionAndUpdateRepliesCannotRepeatACompletedWake(){
        val s=BatchSendSchedule()
        val link=OutgoingJob("photo","wire",a,"transfer.jpg",300,digest)
        val busy=OutgoingJob("note","wire2",a,"note.txt",40,digest)
        val old=s.ticket()
        s.failed(busy.id,0,false)
        s.failed(link.id,0,true)
        assertTrue(s.peerReady())
        assertFalse(s.peerReady())
        s.failed(link.id,120,true,old)
        assertEquals(link,s.next(listOf(busy,link),121))
        assertNull(s.next(listOf(busy),121))
        s.done(link.id)
        assertFalse(s.peerReady())
    }
    @Test fun authenticatedReturnWakesOnlyLinkFailuresAndPreservesTheActiveBatch(){
        val batch=OutgoingBatch(a,"current")
        assertTrue(batch.acceptsPhoto(a,true))
        assertFalse(batch.acceptsPhoto("other",true))
        assertFalse(OutgoingBatch().acceptsPhoto(a,true))
        assertFalse(batch.acceptsPhoto("",false))
        val schedule=BatchSendSchedule()
        val oldRoute=schedule.ticket()
        val link=OutgoingJob("link","one",a,"photo.jpg",300,digest,camera=true)
        val busy=OutgoingJob("busy","two",a,"notes.txt",40,digest)
        schedule.failed(busy.id,0,false)
        schedule.failed(link.id,0,true)
        assertNull(schedule.next(listOf(link,busy),100))
        assertTrue(schedule.peerReady())
        assertEquals(link,schedule.next(listOf(link,busy),101))
        assertNull(schedule.next(listOf(busy),101))
        schedule.failed(link.id,102,true,oldRoute)
        assertEquals(link,schedule.next(listOf(link,busy),103))
        schedule.failed(link.id,104,true,schedule.ticket())
        assertNull(schedule.next(listOf(link,busy),105))
    }

    @Test fun transferDecisionSurvivesBatchBoundariesAndIdTies() {
        fun job(id:String,size:Long,age:Long)=OutgoingJob(id,id,a,id,size,digest,updated=age)
        val schedule=BatchSendSchedule()
        val jobs=List(134){job("other"+it,1000,0)}+listOf(job("b",3,1),job("a",3,1),job("c",3,2))
        assertEquals("a",schedule.next(jobs,0)?.id)
        schedule.failed("a",0,false)
        assertEquals("b",schedule.next(jobs,0)?.id)
        schedule.failed("b",0,true)
        assertNull(schedule.next(jobs,10))
        assertEquals(1990L,schedule.waitMillis(jobs,10))
        schedule.networkChanged()
        // Reconnecting wakes only the link failure. The per-file retry
        // must wait until its deadline before the original ID tie applies.
        assertEquals("b",schedule.next(jobs,10)?.id)
        assertEquals("b",schedule.next(jobs,1999)?.id)
        assertEquals("a",schedule.next(jobs,2000)?.id)
        assertFalse(MoriTransfer.mayMark("sending","sent",false,true,false))
        assertFalse(MoriTransfer.mayMark("sending","sent",true,false,false))
        assertFalse(MoriTransfer.mayMark("sent","paused",true,true,false))
        assertFalse(MoriTransfer.mayMark("cancelled","sending",true,true,false))
        assertTrue(MoriTransfer.mayMark("sending","sent",true,true,false))
    }
}
