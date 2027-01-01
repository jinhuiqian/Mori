package dev.mori

import java.io.Closeable
import java.io.IOException
import kotlinx.coroutines.CancellationException
import org.junit.Assert.*
import org.junit.Test

class MoriLinkTest {
    @Test fun delayedTlsCannotReplaceTheSocketOnANewerRoute() {
        val session = ReconnectSession()
        val old = session.ticket()
        var rawCloses = 0
        var wrappedCloses = 0
        var newCloses = 0
        session.track(Closeable { rawCloses++ }, old)
        session.release()
        val next = session.ticket()
        assertFalse(session.current(old))
        assertTrue(session.current(next))
        session.track(Closeable { newCloses++ }, next)
        val error = runCatching { session.track(Closeable { wrappedCloses++ }, old) }.exceptionOrNull()
        assertTrue(error is IOException)
        session.release(old)
        assertEquals(1, rawCloses)
        assertEquals(1, wrappedCloses)
        assertEquals(0, newCloses)
        session.close()
        assertEquals(1, newCloses)
        assertFalse(session.current(next))
        assertTrue(runCatching { session.check(next) }.exceptionOrNull() is CancellationException)
    }

    @Test fun onlyTheCurrentInactivePeerMayBeRequestedOnTap(){
        val link=PeerLink("work",11,false,"DEVICE_INACTIVE")
        assertTrue(link.canRequestPhone("work",11))
        assertFalse(link.canRequestPhone("home",11))
        assertFalse(link.canRequestPhone("work",12))
        assertFalse(link.copy(connected=true).canRequestPhone("work",11))
        assertFalse(link.copy(error="AUTH_REJECTED").canRequestPhone("work",11))
        assertFalse(link.copy(peer="").canRequestPhone("",11))
        assertTrue(LinkPresentation.selectedStatus("inactive").contains("切回"))
        assertNotEquals(LinkPresentation.selectedStatus("attention"),LinkPresentation.selectedStatus("reconnecting"))
    }

    @Test fun openingAnOfflineForegroundWakesOnlyMissingChannelsOnTheLan(){
        val visible=1 or 2 or 4 or 8 or 32 or 64 or 128 or 256
        assertEquals(1 or 4,MoriLink.service(0,visible,4,4))
        assertEquals(1 or 4 or 16 or 32,MoriLink.service(0,visible xor 128,4,4))
        assertEquals(1 or 4 or 8 or 32,MoriLink.service(0,visible,3,4))
        assertEquals(1 or 4 or 8,MoriLink.service(0,visible xor 32,3,4))
        assertEquals(1,MoriLink.service(0,1,4,4))
    }

    @Test fun aRepeatedSelectionNeverPublishesAnOldCallback() {
        assertTrue(MoriLink.canPublish(true, 12, 12))
        assertFalse(MoriLink.canPublish(false, 12, 12))
        assertFalse(MoriLink.canPublish(true, 12, 14))
        val current = LinkPresentation.snapshot(
            "work", 14, true, true, PeerLink("work", 12, true, "AUTH_REJECTED"),
            false, true, true, true, true
        )
        assertEquals("reconnecting",current["phase"])
        assertEquals(true,current["canRetry"])
        val other = LinkPresentation.snapshot(
            "home", 12, true, true, PeerLink("work", 12, true, "DEVICE_INACTIVE"),
            true, true, true, true, true
        )
        assertEquals("partial",other["phase"])
        assertEquals("设备互通已连接，文件连接正在恢复。",other["detail"])
    }

    @Test fun healthMatchesTheExistingConnectionAndPermissionPrecedence() {
        for (flags in 0..511) {
            fun enabled(bit:Int) = (flags and bit) != 0
            val paired=enabled(1)
            val network=enabled(2)
            val same=enabled(4)
            val files=same&&enabled(8)
            val sync=enabled(16)
            val clipboard=enabled(64)
            val notices=enabled(128)
            val permission=enabled(256)
            for (code in listOf("", "DEVICE_INACTIVE", "AUTH_REJECTED", "PAIR_READ", "CLOCK_SKEW", "VERSION_MISMATCH", "unreachable")) {
                val error = if (same) code else ""
                val original = when {
                    !paired -> "unpaired"
                    files && sync -> "ready"
                    files || sync -> "partial"
                    !network -> "network"
                    error == "DEVICE_INACTIVE" -> "inactive"
                    error in setOf("AUTH_REJECTED","PAIR_READ","CLOCK_SKEW","VERSION_MISMATCH") -> "attention"
                    else -> "reconnecting"
                }
                val view = LinkPresentation.snapshot("current", 4, paired, network,
                    PeerLink(if(same) "current" else "other",4,enabled(8),code),
                    sync,enabled(32),clipboard,notices,permission)
                assertEquals(original, view["phase"])
                assertEquals(paired && network && original in setOf("partial","reconnecting"), view["canRetry"])
                @Suppress("UNCHECKED_CAST")
                val services = view["services"] as List<Map<String,String>>
                assertEquals(if(files) "已连接" else "等待恢复",services[0]["value"])
                assertEquals(if(!clipboard) "本机已关闭" else if(sync) "本机已开启" else "等待恢复",services[1]["value"])
                assertEquals(if(!notices) "本机已关闭" else if(!permission) "需要通知权限" else if(sync) "接收已就绪" else "等待恢复",services[2]["value"])
            }
        }
    }

    @Test fun onlyChangedActiveRoutesRestartTheirOwners() {
        assertEquals(MoriLink.NO_CHANGE,MoriLink.route(false,true,true,true,true))
        assertEquals(MoriLink.NO_CHANGE,MoriLink.route(true,false,true,true,true))
        assertEquals(MoriLink.NO_CHANGE,MoriLink.route(true,true,false,true,true))
        assertEquals(MoriLink.OTHER_INTERFACE,MoriLink.route(true,true,true,false,true))
        assertEquals(MoriLink.PATH_LOST,MoriLink.route(true,true,true,true,false))
        assertEquals(MoriLink.PATH_REPLACED,MoriLink.route(true,true,true,true,true))
        assertEquals(4,MoriLink.manualRetry(true,true,true,2000,4999))
        assertEquals(0,MoriLink.manualRetry(true,true,true,2000,5000))
        assertEquals(3,MoriLink.manualRetry(true,true,false,0,5000))
        assertEquals(2,MoriLink.manualRetry(true,false,true,0,5000))
        assertEquals(1,MoriLink.manualRetry(false,true,true,0,5000))
    }

    @Test fun optionalSyncStatusDoesNotMaskOfflineOrOutdatedPeer() {
        assertEquals(0,MoriLink.syncStatus(false,1,true))
        assertEquals(1,MoriLink.syncStatus(true,0,true))
        assertEquals(2,MoriLink.syncStatus(true,1,true))
        assertEquals(3,MoriLink.syncStatus(true,1,false))
        for(online in listOf(false,true)) for(clipboard in listOf(false,true)){
            val locked=SyncNotificationPresentation.build(online,"PC",clipboard,42,true)
            assertFalse(locked.subtitle.contains("42"))
            assertEquals("待办",locked.todoActionLabel)
        }
    }
}
