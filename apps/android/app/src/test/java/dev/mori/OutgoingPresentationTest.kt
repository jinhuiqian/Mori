package dev.mori

import org.junit.Assert.*
import org.junit.Test

class OutgoingPresentationTest {
    private fun state(awaiting: Boolean = false) = FileTransferState(
        progress = 100, busy = true, eventId = 0, awaitingReceipt = awaiting, transferId = "first"
    )

    @Test fun fullPayloadDoesNotClaimRecipientSaved() {
        assertEquals("transferring", outgoingPresentationState("sending", "first", state()))
        assertEquals("awaitingReceipt", outgoingPresentationState("sending", "first", state(true)))
        assertEquals("saved", outgoingPresentationState("sent", "first", state(true)))
    }

    @Test fun nextFileDoesNotInheritPreviousFilesReceiptWaitOrProgress() {
        assertEquals(100, state(true).progressFor("first"))
        assertEquals(0, state(true).progressFor("next"))
        assertEquals("transferring", outgoingPresentationState("sending", "next", state(true)))
        assertFalse(state(true).copy(busy = false).waitingForReceipt("first"))
    }

    @Test fun interruptedOrCancelledTaskCannotStayInReceiptWait() {
        assertEquals("interrupted", outgoingPresentationState("paused", "first", state(true)))
        assertEquals("cancelled", outgoingPresentationState("cancelled", "first", state(true)))
        assertEquals("failed", outgoingPresentationState("failed", "first", state(true)))
    }

    @Test fun onlyTheDisplayedBatchAndComputerCanCancel() {
        val batch = OutgoingBatch("office", "batch-1")
        assertTrue(batch.canCancel("office", "batch-1", true))
        assertFalse(batch.canCancel("office", "batch-2", true))
        assertFalse(batch.canCancel("home", "batch-1", true))
        assertFalse(batch.canCancel("office", "batch-1", false))
        assertFalse(OutgoingBatch().canCancel("", "", true))
    }

    @Test fun changingComputerHidesThePreviousFilenameAndCancelTarget() {
        val active = state().copy(fileName = "private.docx", message = "正在发送 private.docx")
        val batch = OutgoingBatch("one", "8")
        val visible = batch.presentation("one", active)
        assertEquals("first", visible["transferId"])
        assertEquals("private.docx", visible["fileName"])
        assertEquals("8", visible["batchId"])
        for (peer in listOf("two", "")) {
            val view = batch.presentation(peer, active)
            assertEquals(true, view["busy"])
            for (key in listOf("batchId", "fileName", "transferId")) assertEquals("", view[key])
            assertEquals(0, view["progress"])
            assertFalse(view.values.any { it.toString().contains("private.docx") })
            assertEquals("", batch.presentation(peer, active.copy(busy = false))["message"])
        }
        assertEquals("", batch.presentation("one", active.copy(busy = false))["batchId"])
    }
}
