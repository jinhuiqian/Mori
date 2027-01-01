package dev.mori

import org.junit.Assert.*
import org.junit.Test

class ComputerAccessTest {
    private val home = PairConfig("192.168.0.10", 32100, "local-test-pin", "home-test-token")
    private val work = home.copy(token = "different-test-token")

    @Test fun photoAccessIsIndependentOfFolderAccessAndControl() {
        val browserGrants = setOf(home.identity,work.identity)
        val mediaGrants = setOf(home.identity)
        assertTrue(ComputerAccess.granted(work.identity,browserGrants))
        assertFalse(ComputerAccess.granted(work.identity,mediaGrants))
        assertTrue(ComputerAccess.granted(home.identity,mediaGrants))
        assertNotEquals(ComputerAccess.LIBRARY,ComputerAccess.CONTROL)
        assertNotEquals(ComputerAccess.LIBRARY,ComputerAccess.MEDIA)
        assertNotEquals(ComputerAccess.CLIPBOARD,ComputerAccess.LIBRARY)
        assertNotEquals(ComputerAccess.CLIPBOARD,ComputerAccess.CONTROL)
        assertNotEquals(ComputerAccess.CLIPBOARD,ComputerAccess.MEDIA)
    }

    @Test fun removingOneFolderDoesNotRevokeTheOtherComputersAccess() {
        val root = "content://synthetic/tree/folder"
        val homeKey = ComputerAccess.rootsKey(home.identity)
        val workKey = ComputerAccess.rootsKey(work.identity)
        val homeName = ComputerAccess.aliasKey(home.identity,root)
        val workName = ComputerAccess.aliasKey(work.identity,root)
        val prefs = mapOf(homeKey to setOf(root),workKey to setOf(root), homeName to "Home", workName to "Work")
        assertNotEquals(homeKey,workKey)
        assertNotEquals(homeName,workName)
        assertTrue(ComputerAccess.stillUsed(root,prefs-homeKey))
        assertFalse(ComputerAccess.stillUsed(root,prefs-homeKey-workKey))
    }

    @Test fun oldSelectionsNeedAnUnambiguousOwner() {
        assertEquals(home.identity,ComputerAccess.legacyOwner(home.identity,listOf(home.identity)))
        assertNull(ComputerAccess.legacyOwner(home.identity,listOf(home.identity,work.identity)))
        assertNull(ComputerAccess.legacyOwner(home.identity,listOf(work.identity)))
        assertNull(ComputerAccess.legacyOwner("",emptyList()))
    }


    @Test fun aGrantBelongsToOnePairAndSurvivesAnAddressChange() {
        val allowed = setOf(home.identity)
        assertTrue(ComputerAccess.granted(home.identity, allowed))
        assertTrue(ComputerAccess.granted(home.copy(host="192.168.0.42",port=32999).identity, allowed))
        assertFalse(ComputerAccess.granted(work.identity, allowed))
        assertFalse(ComputerAccess.granted(home.copy(pin="replacement-test-pin").identity, allowed))
        assertFalse(ComputerAccess.granted(home.identity, emptySet()))
        assertFalse(ComputerAccess.granted("", setOf("")))
        assertFalse(ComputerAccess.granted("Office", setOf("Office")))
    }

    @Test fun anInvitationCannotFollowAComputerSwitchOrReturnToTheSameName() {
        val invite = MirrorConsent(home.identity, 22L, true)
        assertTrue(invite.matches(home.identity, 22))
        assertFalse(invite.matches(work.identity, 22))
        assertFalse(invite.matches(home.identity, 24))
        assertFalse(MirrorConsent("", 22, true).matches("", 22))
        assertFalse(MirrorConsent(home.identity,-1,true).matches(home.identity,-1))
    }

    @Test fun phoneRequestsRequireDesktopAcceptanceAndCannotMoveToAnotherPeer() = kotlinx.coroutines.runBlocking {
        val target=MirrorConsent(home.identity,22,true)
        val cancelled=mutableListOf<String>()
        var handedOff:MirrorConsent?=null
        var current=true
        suspend fun start(request:suspend ()->String) = launchPhoneMirror(
            target,{current},{false},request,{cancelled.add(it)}
        ){ grant,ticket -> assertEquals("ready",ticket); handedOff=grant }
        val switched=runCatching { start { current=false; "stale" } }
        assertTrue(switched.exceptionOrNull() is BridgeFailure)
        assertNull(handedOff)
        assertEquals(listOf("stale"),cancelled)
        current=true
        val failure=runCatching { launchPhoneMirror(target,{true},{true},{"failed"}, {cancelled.add(it)}){_,_->error("permission dialog unavailable")} }
        assertTrue(failure.isFailure)
        assertEquals(listOf("stale","failed"),cancelled)
        start { "ready" }
        assertEquals(target.restrict(false),handedOff)
        assertEquals(listOf("stale","failed"),cancelled)
    }

    @Test fun viewOnlyCannotBecomeControllableByReopeningTheSystemDialog() {
        val granted = MirrorConsent(home.identity, 22, true)
        val viewOnly = granted.restrict(false)
        assertFalse(viewOnly.control)
        assertFalse(viewOnly.restrict(true).control)
        assertFalse(viewOnly.restrict(true).permitsInput(true, true, true, true))
    }

    @Test fun keyboardAndPointerShareAllPermissionRequirements() {
        for (mask in 0..31) {
            fun bit(i: Int) = mask and (1 shl i) != 0
            val consent = MirrorConsent(home.identity,22,bit(0))
            assertEquals(mask == 31, consent.permitsInput(bit(1),bit(2),bit(3),bit(4)))
        }
    }
}
