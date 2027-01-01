package dev.mori

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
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

@RunWith(AndroidJUnit4::class)
class ReceivedFileBannerTest {
 @get:Rule val notificationPermission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 @Test fun receivedFileUsesBannerAndAppearsWithoutOpeningNotificationShade(){
  val instrumentation=InstrumentationRegistry.getInstrumentation()
  val context=instrumentation.targetContext
  val manager=context.getSystemService(NotificationManager::class.java)
  manager.createNotificationChannel(NotificationChannel("files_received","收到文件",NotificationManager.IMPORTANCE_DEFAULT))
  val notification=ReceivedFileNotification.build(context)
  assertEquals("files_received_banner_v2",notification.channelId)
  assertEquals(NotificationManager.IMPORTANCE_HIGH,manager.getNotificationChannel(notification.channelId).importance)
  assertEquals(Notification.VISIBILITY_PRIVATE,notification.visibility)
  assertEquals(0,notification.flags and Notification.FLAG_ONLY_ALERT_ONCE)
  assertNotNull(notification.contentIntent)
  val device=UiDevice.getInstance(instrumentation)
  device.wakeUp();device.pressHome();device.waitForIdle()
  try {
   ReceivedFileNotification.show(context)
   assertTrue("Received file heads-up must be visible over launcher",device.wait(Until.hasObject(By.pkg("com.android.systemui").text("文件已收到")),5000))
   val folder=File(context.getExternalFilesDir(null),"received-banner-qa").apply{mkdirs()}
   device.takeScreenshot(File(folder,"received-file-heads-up.png"))
  } finally {manager.cancel(ReceivedFileNotification.ID)}
 }
 @Test fun explicitBlockedLegacyChannelRemainsBlocked(){
  val context=InstrumentationRegistry.getInstrumentation().targetContext
  val manager=context.getSystemService(NotificationManager::class.java)
  val old="received_files_blocked_test"
  manager.createNotificationChannel(NotificationChannel(old,"blocked fixture",NotificationManager.IMPORTANCE_NONE))
  val next=AlertChannels.ensure(context,old,"blocked fixture",true)
  assertEquals(NotificationManager.IMPORTANCE_NONE,manager.getNotificationChannel(next).importance)
 }
 @Test fun desktopActionRequestsUseBannerChannels(){
  val context=InstrumentationRegistry.getInstrumentation().targetContext
  val manager=context.getSystemService(NotificationManager::class.java)
  assertEquals(NotificationManager.IMPORTANCE_HIGH,manager.getNotificationChannel(AlertChannels.librarySetup(context)).importance)
 }
}
