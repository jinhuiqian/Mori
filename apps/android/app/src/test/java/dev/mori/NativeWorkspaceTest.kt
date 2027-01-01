package dev.mori

import org.junit.Assert.*
import org.junit.Test

class NativeWorkspaceTest {
    @Test fun commandsKeepTheirOriginalHandlerFamily() {
        for ((method, expected) in listOf(
            "pairing.open" to MoriWorkspace.PAIR_OPEN,
            "pairing.close" to MoriWorkspace.PAIR_CLOSE,
            "pairing.retry" to MoriWorkspace.PAIR_RETRY,
            "pairing.cancel" to MoriWorkspace.PAIR_CANCEL,
            "pairing.choose" to MoriWorkspace.PAIR_CHOOSE,
            "pairing.probe" to MoriWorkspace.PAIR_PROBE,
            "pairing.confirm" to MoriWorkspace.PAIR_CONFIRM,
            "pairing.testOnly" to MoriWorkspace.PAIR_UNKNOWN,
            "setup.close" to MoriWorkspace.SETUP_CLOSE,
            "diagnostics.close" to MoriWorkspace.DIAGNOSTICS_CLOSE,
            "todo.testOnly" to MoriWorkspace.TODO,
            "connection.retry" to MoriWorkspace.CONNECTION_RETRY,
            "mirror.start" to MoriWorkspace.MIRROR_START,
            "mirror.stop" to MoriWorkspace.MIRROR_STOP,
            "library.permissions.shareMedia" to MoriWorkspace.LIBRARY_REQUEST,
            "library.permissions.media" to MoriWorkspace.LIBRARY_REQUEST,
            "library.permissions.addFolder" to MoriWorkspace.LIBRARY_REQUEST,
            "library.permissions.system" to MoriWorkspace.LIBRARY_REQUEST,
            "library.permissions.testOnly" to MoriWorkspace.LIBRARY,
            "setup.testOnly" to MoriWorkspace.SETUP,
            "updates.testOnly" to MoriWorkspace.UPDATES,
            "diagnostics.testOnly" to MoriWorkspace.DIAGNOSTICS,
            "storage.refresh" to MoriWorkspace.STORAGE_REFRESH,
            "storage.clearPreviews" to MoriWorkspace.STORAGE_CLEAR,
            "shares.dismiss" to MoriWorkspace.SHARE_DISMISS,
            "transfers.cancelBatch" to MoriWorkspace.BATCH_CANCEL,
            "files.preview" to MoriWorkspace.FILE_PREVIEW,
            "transfers.preview" to MoriWorkspace.TRANSFER_PREVIEW,
            "settings.set" to MoriWorkspace.SETTINGS,
            "permissions.open" to MoriWorkspace.PERMISSIONS,
            "files.camera" to MoriWorkspace.CAMERA,
            "files.pick" to MoriWorkspace.PICK,
            "history.query" to MoriWorkspace.HISTORY_QUERY,
            "history.get" to MoriWorkspace.HISTORY_GET,
            "history.copy" to MoriWorkspace.HISTORY_COPY,
            "history.delete" to MoriWorkspace.HISTORY_DELETE,
            "history.clear" to MoriWorkspace.HISTORY_CLEAR,
            "history.settings" to MoriWorkspace.HISTORY_SETTINGS,
            "history.openUrl" to MoriWorkspace.HISTORY_OPEN_URL,
            "history.testOnly" to MoriWorkspace.HISTORY_UNKNOWN,
            "messages.clear" to MoriWorkspace.MESSAGES_CLEAR,
            "messages.remove" to MoriWorkspace.MESSAGES_REMOVE,
            "messages.copy" to MoriWorkspace.MESSAGES_COPY,
            "devices.select" to MoriWorkspace.SELECT,
            "incoming.cancel" to MoriWorkspace.INCOMING_CANCEL,
            "incoming.retry" to MoriWorkspace.INCOMING_RETRY,
            "files.delete" to MoriWorkspace.FILE_DELETE,
            "files.share" to MoriWorkspace.FILE_SHARE,
            "transfers.open" to MoriWorkspace.TRANSFER_OPEN,
            "transfers.share" to MoriWorkspace.TRANSFER_SHARE,
            "transfers.remove" to MoriWorkspace.TRANSFER_REMOVE,
            "transfers.retry" to MoriWorkspace.TRANSFER_RETRY,
            "files.open" to MoriWorkspace.FILE_OPEN
        )) assertEquals(method, expected, MoriWorkspace.route(method, true, 9))
        assertEquals(-1,MoriWorkspace.route("files.open",false,42))
        assertEquals(-1,MoriWorkspace.route("files.open",true,0))
        assertEquals(-1,MoriWorkspace.route("files.open",true,101))
        assertEquals(0,MoriWorkspace.route("files.openMore",true,1))
        assertEquals(0,MoriWorkspace.route("files.打开",true,1))
        assertEquals(MoriWorkspace.HISTORY_UNKNOWN,MoriWorkspace.route("history.copy_"+ "x".repeat(1024),true,1))
    }

    @Test fun inactiveAndReplacedListenersCannotConsumeAnEvent() {
        val channel = WorkspaceEvents()
        channel.restore(16)
        assertEquals(17L, channel.navigate())
        channel.changeListener()
        val firstListener = channel.listener
        assertEquals(0L,channel.publish(0, firstListener, true))
        channel.resume()
        val first = channel.visibility
        assertEquals(1L,channel.publish(first, firstListener, false))
        assertEquals(0L,channel.publish(first, firstListener, false))
        assertEquals(2L,channel.stop(true))
        assertEquals(0L,channel.publish(first, firstListener, true))
        channel.resume()
        assertEquals(0L,channel.publish(first, firstListener, true))
        assertEquals(3L,channel.publish(channel.visibility, firstListener, false))
        channel.changeListener()
        assertEquals(0L,channel.publish(channel.visibility, firstListener, true))
        assertEquals(4L,channel.publish(channel.visibility, channel.listener, false))
        channel.refresh()
        assertEquals(5L,channel.publish(channel.visibility, channel.listener, false))
        assertEquals(0L,channel.stop(false))
    }

    @Test fun staleResponsesCannotBeRelabeledAsCurrent() {
        assertFalse(MoriWorkspace.current(false,8,8))
        assertFalse(MoriWorkspace.current(true,7,8))
        assertFalse(MoriWorkspace.current(true,-1,8))
        assertTrue(MoriWorkspace.current(true,8,8))
        for (bits in 0..15) {
            val expected=when {
                bits and 1==0 -> 3
                bits and 6!=6 -> 1
                bits and 8==0 -> 2
                else -> 0
            }
            assertEquals(expected,MoriWorkspace.snapshot(bits,5,5))
        }
        assertEquals(1,MoriWorkspace.snapshot(15,4,5))
    }

    @Test fun fileNotificationsWaitForRestorationAndCannotChangeDevices(){
        val direct=PendingFilesRoute("A")
        assertFalse(direct.ready("","",restored=false,locked=false))
        assertFalse(direct.ready("A","A",restored=true,locked=true))
        assertTrue(direct.ready("A","A",restored=true,locked=false))
        assertFalse(direct.ready("B","B",restored=true,locked=false))
        assertFalse(direct.ready("A","A",restored=true,locked=false))
        assertFalse(PendingFilesRoute("A").ready("A","B",restored=true,locked=false))
        assertFalse(PendingFilesRoute("").ready("","",restored=true,locked=false))
        assertTrue(PendingFilesRoute(null).ready("B","B",restored=true,locked=false))
    }

    @Test fun androidEntryRoutesKeepTheirPriorityWhenIntentsOverlap(){
        val pages=listOf("todo","clipboard","library","setup","updates","diagnostics","messages","settings","files")
        for(bits in 0..511){
           val first=pages.indices.firstOrNull{ bits and (1 shl it) != 0 } ?: 0
           assertEquals(pages[first],MoriWorkspace.pageName(bits))
        }
    }
}
