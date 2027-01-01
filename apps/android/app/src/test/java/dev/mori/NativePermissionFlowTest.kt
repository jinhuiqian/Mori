package dev.mori

import org.junit.Assert.*
import org.junit.Test

class NativePermissionFlowTest {
    private val granted=SetupFacts(true,true,true,true,false)
    private fun advance(guide:NativeSetup,id:String="a",epoch:Long=7,visible:Boolean=true,
                        unlocked:Boolean=true,onPage:Boolean=true,facts:SetupFacts=granted)=
        guide.advance(id,epoch,true,visible,unlocked,onPage,false){facts}

    @Test fun notificationRequestFollowsAndroidAndDoesNotLoopOnDenial(){
        assertEquals(MoriPermissions.READY,MoriPermissions.destination(false,false,true,false,false))
        assertEquals(MoriPermissions.SETTINGS,MoriPermissions.destination(false,true,false,false,false))
        assertEquals(MoriPermissions.PROMPT,MoriPermissions.destination(true,false,false,false,false))
        assertEquals(MoriPermissions.SETTINGS,MoriPermissions.destination(true,false,false,true,false))
        assertEquals(MoriPermissions.PROMPT,MoriPermissions.destination(true,false,false,true,true))
        assertEquals(MoriPermissions.READY,MoriPermissions.destination(true,true,true,true,false))
        val g=NativeSetup()
        assertTrue(g.begin("a",7,true,false))
        assertEquals(SetupStep.NOTIFICATIONS,SetupPolicy.next(granted.copy(sms=false,notifications=false),!g.connectionOnly))
        g.await(SetupStep.NOTIFICATIONS)
        g.delivered(SetupStep.SMS)
        assertEquals(MoriSetup.NONE,advance(g))
        g.delivered(SetupStep.NOTIFICATIONS)
        assertEquals(MoriSetup.DENIED,advance(g,facts=granted.copy(notifications=false)))
        g.pause()
        assertEquals(MoriSetup.NONE,advance(g))
    }

    @Test fun callbacksWaitForResumeAndUnlockAndNeverCrossComputers(){
        val g=NativeSetup()
        assertTrue(g.begin("a",7,false,false))
        g.await(SetupStep.SMS)
        g.delivered(SetupStep.SMS)
        assertEquals(MoriSetup.NONE,advance(g,visible=false))
        assertEquals(MoriSetup.NONE,advance(g,unlocked=false))
        assertEquals(MoriSetup.DIFFERENT_DEVICE,advance(g,"b"))
        assertEquals(MoriSetup.DIFFERENT_DEVICE,advance(g,epoch=9))
        assertEquals(MoriSetup.PAUSE,advance(g,onPage=false))
        assertEquals(MoriSetup.CONTINUE,advance(g))
        assertNull(g.waiting)
    }

    @Test fun recreationUsesActualGrantAndLateServiceStartCannotResumeANewRun(){
        val restored=NativeSetup()
        restored.restore("a",7,true,SetupStep.BATTERY)
        assertEquals(MoriSetup.NONE,advance(restored,visible=false))
        assertEquals(MoriSetup.CONTINUE,advance(restored))
        restored.await(SetupStep.BACKGROUND)
        val ticket=restored.run
        restored.pause()
        assertTrue(restored.begin("a",7,true,false))
        restored.await(SetupStep.BACKGROUND)
        assertFalse(restored.backgroundFinished(ticket))
        assertTrue(restored.backgroundFinished(restored.run))
        val another=NativeSetup()
        another.restore("a",7,false,SetupStep.SMS)
        assertEquals(MoriSetup.DENIED,advance(another,facts=granted.copy(sms=false)))
    }

    @Test fun outstandingPickerCannotBeReboundAfterCancelOrSwitch(){
        val g=NativeSetup()
        assertFalse(g.begin("a",7,false,true))
        assertTrue(g.begin("a",7,false,false))
        g.await(SetupStep.SMS)
        g.pause()
        assertFalse(g.begin("b",8,true,false))
        g.delivered(SetupStep.SMS)
        assertTrue(g.begin("b",8,true,false))
        fun result(visible:Boolean=true,ready:Boolean=true,page:Boolean=true,epoch:Long=4)=
            MoriPermissions.result(ready,visible,true,true,page,false,true,4,epoch)
        assertEquals(MoriPermissions.WAIT,result(ready=false))
        assertEquals(MoriPermissions.WAIT,result(visible=false))
        assertEquals(MoriPermissions.CANCEL,result(page=false))
        assertEquals(MoriPermissions.DEVICE_CHANGED,result(epoch=6))
        assertEquals(MoriPermissions.APPLY,result())
    }
}
