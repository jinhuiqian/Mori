package dev.mori

import org.junit.Assert.*
import org.junit.Test

class MirrorInvitationsTest {
    private val a="a".repeat(32)
    private val b="b".repeat(32)
    @Test fun reissuedOfferInvalidatesAnOlderAndroidConfirmation(){
        val screen=MirrorInvitations()
        assertTrue(screen.open("work","",a,1))
        assertFalse(screen.open("work","",a,2))
        assertTrue(screen.open("work","",b,3))
        assertFalse(screen.close("work","",a))
        assertFalse(screen.valid("work","",a,5))
        assertTrue(screen.valid("work","",b,5))
        assertFalse(screen.valid("home","",b,5))
        assertTrue(screen.close("work","",b))
        assertFalse(screen.valid("work","",b,6))
    }
    @Test fun phoneAndDesktopInvitationsAreNotInterchangeable(){
        val screen=MirrorInvitations()
        assertFalse(screen.open("work","","",0))
        assertFalse(screen.open("work",a,b,0))
        assertFalse(screen.open("work","bad","",0))
        assertTrue(screen.open("work",a,"",5))
        assertFalse(screen.valid("work","",a,30))
        assertFalse(screen.close("home",a,""))
        assertFalse(screen.close("work","",a))
        assertTrue(screen.valid("work",a,"",60004))
        assertFalse(screen.valid("work",a,"",60005))
        assertTrue(screen.open("work",b,"",70000))
        assertEquals(b,screen.clear()?.request)
        assertFalse(screen.valid("work",b,"",70001))
    }
    @Test fun explicitRefusalsAreNeverTreatedAsGrantsOrTimeouts(){
        assertEquals("mirror_declined",MirrorInvitations.declined("declined").code)
        assertEquals("mirror_cancelled",MirrorInvitations.declined("cancelled").code)
        assertEquals("mirror_expired",MirrorInvitations.declined("expired").code)
    }
}
