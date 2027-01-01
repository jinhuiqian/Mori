package dev.mori

import java.util.UUID
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class OutgoingRetryTest {
    @get:Rule val temp = TemporaryFolder()

    private val id = UUID.randomUUID().toString()
    private val peer = "A".repeat(64)
    private val source = SentFile(id, "报价单.pdf", 4, original = "报价单.pdf")
    private val file by lazy { temp.newFile(source.name).apply { writeText("1234") } }
    private val job by lazy {
        OutgoingJob(id, "a".repeat(32), peer, source.name, 4, hashFile(file), "failed", "offline")
    }

    private fun rejects(code: String, block: () -> Unit) {
        val failure = runCatching(block).exceptionOrNull()
        assertTrue(failure is BridgeFailure)
        assertEquals(code, (failure as BridgeFailure).code)
    }

    @Test fun progressNoticesHideNamesAndWaitForTheFinalReceipt() {
        val raw="财务文件.pdf"
        val sample=FileTransferState("正在准备 1/3 · $raw",10,true,raw,eventId=1L)
        assertEquals(SendNotice("正在准备文件"),sample.sendingNotice())
        val uploading=sample.copy(transferId=id,message="正在发送")
        assertEquals(SendNotice("正在发送 · 10%",10),uploading.sendingNotice())
        assertEquals(99,uploading.copy(progress=100).sendingNotice().progress)
        assertNull(uploading.copy(progress=100,awaitingReceipt=true).sendingNotice().progress)
        assertFalse(uploading.copy(message=raw).sendingNotice().caption.contains(raw))
        assertEquals("等待连接 · 恢复后自动续传",sample.copy(message="等待连接 · $raw").sendingNotice().caption)
    }

    @Test fun validatedLocalCopyCannotChangeBetweenCheckingAndUpload(){
        var checks=0
        val original=VerifiedSend.check(file,job){checks++}
        assertTrue(checks>=2)
        assertEquals(hashFile(file,2),original.prefix(2){})
        assertEquals(job.hash,original.prefix(job.size){})
        file.appendText("5")
        rejects("FILE_CHANGED"){original.requireUnchanged()}
        rejects("FILE_CHANGED"){original.prefix(1){}}
        file.writeText("4321")
        rejects("FILE_CHANGED"){VerifiedSend.check(file,job){}}
        assertThrows(java.util.concurrent.CancellationException::class.java){
            VerifiedSend.check(file,job){throw java.util.concurrent.CancellationException()}
        }
    }
    @Test fun labelsDuringPreflightBelongOnlyToTheMatchingAttempt(){
        val active=job.copy(phase="sending")
        for(step in SendingStep.entries){
            val now=FileTransferState(source.name,0,true,source.name,eventId=6L,transferId=id,step=step)
            assertEquals(SendNotice(step.caption),now.sendingNotice())
            assertFalse(now.sendingNotice().caption.contains(source.name))
            assertEquals(step.rowLabel,deliveryLabel(source,active,now))
            assertEquals("正在发送",deliveryLabel(source,active,now.copy(transferId="other")))
            assertEquals("电脑已保存",deliveryLabel(source,active.copy(phase="sent"),now))
        }
    }

    @Test fun queuedSharesRemainBoundToTheOriginalComputerAndVisit(){
        val target=ShareTarget(peer,71L)
        assertTrue(target.current(peer,71L))
        assertFalse(target.current("B".repeat(64),71L))
        assertFalse(target.current(peer,73L))
        assertFalse(ShareTarget("",71L).current("",71L))
    }

    @Test fun queuedShareIsClaimedOnceAndOldCancellationCannotConsumeANewerShare(){
        val slot=ShareHandoff()
        val target=ShareTarget(peer,7)
        val active=OutgoingBatch(peer,"first")
        assertNull(slot.reserve(target,1,OutgoingBatch(),true))
        assertNull(slot.reserve(target.copy(peer="different"),1,active,true))
        assertNull(slot.reserve(target,51,active,true))
        val next=slot.reserve(target,5,active,true)!!
        assertEquals(5,slot.waiting.value?.count)
        assertTrue(slot.current(next.id,target))
        assertFalse(slot.current(next.id,target.copy(generation=8)))
        assertNull(slot.reserve(target,1,active,true))
        slot.cancelAfter("older")
        assertTrue(slot.current(next.id,target))
        slot.cancelAfter(active.id)
        assertNull(slot.waiting.value)
        val newer=slot.reserve(target,1,OutgoingBatch(),false)!!
        assertFalse(slot.release(next.id))
        assertTrue(slot.current(newer.id,target))
        assertTrue(slot.release(newer.id))
        assertFalse(slot.release(newer.id))
    }

    @Test fun cameraFlagFollowsThePhotoThroughResumeButNotOrdinaryUploads() {
        val photo = job.copy(name = "Mori_fixture.jpg", camera = true)
        val retry = OutgoingRetry(source, file, peer, photo).verify()
        assertTrue(retry.fileOffer(false).getBoolean("camera"))
        assertTrue(retry.fileOffer(true).getBoolean("camera"))
        assertFalse(job.copy(name = photo.name).fileOffer(false).has("camera"))
        rejects("PAIR_CHANGED") { OutgoingRetry(source, file, "B".repeat(64), photo).verify() }
    }

    @Test fun cameraResendRequiresTheSamePhotoAttemptAndCurrentComputer() {
        val photo = CameraDelivery(id, peer, 12L, started = true)
        val failed = job.copy(camera = true)
        assertTrue(photo.canRetry(failed, failed, peer, 12L))
        assertFalse(photo.canRetry(failed, failed, peer, 13L))
        assertFalse(photo.canRetry(failed, failed, "C".repeat(64), 12L))
        assertFalse(photo.canRetry(job, job, peer, 12L))
        assertFalse(photo.canRetry(failed, failed.copy(wire = "b".repeat(32)), peer, 12L))
        assertFalse(photo.canRetry(failed, failed.copy(id = "old"), peer, 12L))
        assertFalse(photo.canRetry(failed, null, peer, 12L))
        assertEquals(CameraEvent.Unknown, photo.event(job))
        assertEquals(CameraEvent.Unknown, photo.event(null))
        for (phase in listOf("sent", "cancelled", "removed", "sending", "paused", "queued")) {
            val changed = failed.copy(phase = phase)
            assertFalse(photo.canRetry(failed, changed, peer, 12L))
            assertFalse(photo.canRetry(changed, changed, peer, 12L))
        }
        val queued = failed.copy(phase = "queued")
        val asleep = CameraDelivery(id, peer, 12L, started = false)
        assertTrue(asleep.canRetry(queued, queued, peer, 12L))
        assertEquals(CameraEvent.Retained, asleep.event(queued))
        assertEquals(CameraEvent.Waiting, photo.event(queued))
        assertEquals(CameraEvent.Delivered, asleep.event(queued.copy(phase = "sent")))
        assertEquals(CameraEvent.Removed, asleep.event(queued.copy(phase = "removed")))
    }

    @Test fun menuFollowsOnlyItsOwnFileAndAttempt(){
        val actions=FileActions(sent=true,retry=true)
        val current=SentOperation(source,job,FileOp.Delete,actions)
        assertEquals(FileOp.Open,actions.tap)
        assertEquals(FileOp.Details,actions.copy(hasCopy=false).tap)
        assertTrue(current.matches(job,peer,actions))
        assertFalse(current.matches(job.copy(camera=!job.camera),peer,actions))
        assertTrue(actions.destructive)
        assertFalse(actions.copy(hasCopy=false).destructive)
        val history = actions.copy(hasCopy=false)
        assertEquals("删除记录",history.removeLabel)
        assertEquals(FileOp.Delete, history.direct)
        assertFalse(history.hasMenu || history.canRetry)
        assertEquals(null, history.copy(remove=false).direct)
        assertEquals(FileOp.Share, FileActions(remove=false).direct)
        assertTrue(FileActions().hasMenu && actions.hasMenu)
        assertEquals("删除副本和记录",actions.removeLabel)
        assertFalse(current.matches(null,peer,actions))
        assertFalse(current.matches(job.copy(wire="b".repeat(32)),peer,actions))
        assertFalse(current.matches(job.copy(phase="sending"),peer,actions))
        assertFalse(current.matches(job,peer,actions.copy(hasCopy=false)))
        assertFalse(current.matches(job,"B".repeat(64),actions))
        assertEquals("1:05",videoTime(64_200L))
        assertEquals("1:04:00",videoTime(3_840_000L))
        assertEquals("",videoTime(0))
    }

    @Test fun onlyIdleRecoverableCopiesShowRetry() {
        for (p in listOf("failed", "paused", "cancelled")) {
            assertTrue(canRetryOutgoing(p, true, false))
            assertFalse(canRetryOutgoing(p, true, true))
            assertFalse(canRetryOutgoing(p, false, false))
        }
        for (p in listOf("sent", "queued", "sending", "removed", "unknown")) {
            assertFalse(canRetryOutgoing(p, true, false))
            rejects("FILE_BUSY") { OutgoingRetry(source, file, peer, job.copy(phase = p)).verify() }
        }
    }

    @Test fun retryResumesTheOldTransferExceptAfterCancellation() {
        val retry = OutgoingRetry(source, file, peer, job)
        val queued = retry.verify()
        assertEquals("queued", queued.phase)
        assertEquals("", queued.error)
        assertEquals(job.wire, queued.wire)
        assertEquals(job.hash, queued.hash)
        retry.validateCommit(peer, job, source, false)
        val restarted = OutgoingRetry(source, file, peer, job.copy(phase = "cancelled")).verify()
        assertNotEquals(job.wire, restarted.wire)
        assertEquals(peer, restarted.peer)
        assertEquals(id, restarted.id)
    }

    @Test fun abandoningRetryInterruptsTheReadAndKeepsTheOriginalAvailable() {
        val size = 8 * 65536
        file.writeBytes(ByteArray(size) { it.toByte() })
        val retry = OutgoingRetry(source.copy(size = size.toLong()), file, peer, null)
        var polls = 0
        val cancelled = java.util.concurrent.CancellationException("left the transfer page")
        val failure = runCatching {
            retry.verify { if (++polls == 4) throw cancelled }
        }.exceptionOrNull()
        assertSame(cancelled, failure)
        assertEquals(4, polls)
        rejects("PAIR_CHANGED") {
            retry.verify { if (++polls == 9) throw BridgeFailure("PAIR_CHANGED", "电脑已切换") }
        }
        assertEquals(hashFile(file), retry.verify().hash)
    }

    @Test fun receiptOrAutomaticResumeDuringHashCannotBeOverwritten() {
        val retry = OutgoingRetry(source, file, peer, job)
        retry.verify()
        for (p in listOf("sent", "queued", "sending", "removed", "cancelled")) {
            rejects("FILE_BUSY") { retry.validateCommit(peer, job.copy(phase = p), source, false) }
        }
        rejects("FILE_BUSY") { retry.validateCommit(peer, job, source, true) }
        rejects("FILE_BUSY") { retry.validateCommit(peer, null, source, false) }
        rejects("PAIR_CHANGED") { retry.validateCommit("B".repeat(64), job, source, false) }
    }

    @Test fun changedMissingOrReplacedCopyIsNeverResubmitted() {
        val retry = OutgoingRetry(source, file, peer, job)
        retry.verify()
        rejects("FILE_CHANGED") { retry.validateCommit(peer, job, null, false) }
        rejects("FILE_CHANGED") { retry.validateCommit(peer, job, source.copy(original = "other"), false) }
        val stamp = file.lastModified()
        file.writeText("4321")
        assertTrue(file.setLastModified(stamp))
        rejects("FILE_CHANGED") { retry.verify() }
        file.writeText("longer")
        rejects("FILE_CHANGED") { retry.validateCommit(peer, job, source, false) }
    }

    @Test fun stalePendingListCannotStartAnotherAttempt() {
        val queued = job.copy(phase = "queued")
        assertTrue(queued.canBegin(queued))
        assertFalse(queued.canBegin(null))
        assertFalse(queued.canBegin(queued.copy(wire = "b".repeat(32))))
        assertFalse(queued.canBegin(queued.copy(phase = "sent")))
        assertFalse(queued.canBegin(queued.copy(phase = "cancelled")))
        assertFalse(job.canBegin(job))
    }

    @Test fun retainedCopiesStillRequireAnUnchangedDestination() {
        val plan = OutgoingRetry(source, file, peer, null)
        val first = plan.verify()
        assertEquals(peer, first.peer)
        assertEquals(4L, first.size)
        rejects("PAIR_CHANGED") { plan.validateCommit("B".repeat(64), null, source, false) }
        rejects("FILE_BUSY") { plan.validateCommit(peer, first, source, false) }
        plan.validateCommit(peer, null, source, false)
    }
}
