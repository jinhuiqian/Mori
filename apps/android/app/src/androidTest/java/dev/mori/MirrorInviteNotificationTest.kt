package dev.mori

import android.Manifest
import android.app.NotificationManager
import android.app.NotificationChannel
import android.content.Context
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class MirrorInviteNotificationTest {
    @get:Rule val notificationPermission = GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
    private val context get()=InstrumentationRegistry.getInstrumentation().targetContext

    @Test fun oldAppDefaultUpgradesButDisabledChannelStaysDisabled(){
        val manager=context.getSystemService(NotificationManager::class.java)
        for(importance in listOf(NotificationManager.IMPORTANCE_DEFAULT,NotificationManager.IMPORTANCE_NONE)){
            val legacy="qa_mirror_${UUID.randomUUID()}"
            try{
                manager.createNotificationChannel(NotificationChannel(legacy,"隔离迁移测试",importance))
                val id=AlertChannels.ensure(context,legacy,"隔离横幅测试",true)
                assertEquals(if(importance==0)0 else NotificationManager.IMPORTANCE_HIGH,manager.getNotificationChannel(id).importance)
                assertEquals(importance,manager.getNotificationChannel(legacy).importance)
            }finally{
                manager.deleteNotificationChannel(legacy+"_banner_v2")
                manager.deleteNotificationChannel(legacy)
            }
        }
    }

    @Test fun mirrorRequestAppearsAsBannerWithoutOpeningDrawer(){
        val manager=context.getSystemService(NotificationManager::class.java)
        val device=UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
        device.pressHome()
        device.waitForIdle()
        val method=CompanionLink::class.java.getDeclaredMethod("notifyMirror",Context::class.java)
        method.isAccessible=true
        InstrumentationRegistry.getInstrumentation().runOnMainSync{method.invoke(CompanionLink,context)}
        try{
            assertTrue("Projection invitation must appear without pulling notification shade",device.wait(Until.hasObject(By.text("电脑请求手机投屏")),5000))
            val active=manager.activeNotifications.single{it.id==410}.notification
            assertEquals(AlertChannels.mirrorRequests(context),active.channelId)
            assertEquals(NotificationManager.IMPORTANCE_HIGH,manager.getNotificationChannel(active.channelId).importance)
            assertNotNull(active.contentIntent)
            assertNull("Screen sharing still requires a user tap",active.fullScreenIntent)
            assertEquals(60000L,active.timeoutAfter)
            val title=device.findObject(By.text("电脑请求手机投屏"))
            assertTrue(title.visibleBounds.centerY()<device.displayHeight/2)
            device.takeScreenshot(File(context.getExternalFilesDir(null),"qa-mirror-invite-banner.png"))
        }finally{manager.cancel(410)}
    }
}
