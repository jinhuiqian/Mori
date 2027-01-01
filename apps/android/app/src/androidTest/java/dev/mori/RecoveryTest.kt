package dev.mori
import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.rule.GrantPermissionRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.*
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class RecoveryTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 @get:Rule val compose=createAndroidComposeRule<MainActivity>()
 @Before fun prepare(){
  compose.runOnUiThread{BackgroundSyncService.stop(compose.activity)};compose.waitUntil(5000){!BackgroundSyncService.running.value}
  val uri="mori://pair?host=10.0.2.2&port=42699&pin="+"AB".repeat(32)+"&token="+"CD".repeat(32)
  compose.runOnUiThread{Bridge.save(compose.activity,uri);Bridge.failure(BridgeFailure("TEST_RESTORE","test"));Bridge.restore(compose.activity)}
 }
 private fun start(){compose.runOnUiThread{BackgroundSyncService.start(compose.activity)};compose.waitUntil(5000){BackgroundSyncService.running.value}}
 @Test fun restoresUnexpectedServiceStop(){
  start();compose.runOnUiThread{compose.activity.stopService(Intent(compose.activity,BackgroundSyncService::class.java))};compose.waitUntil(5000){!BackgroundSyncService.running.value}
  Assert.assertTrue(BackgroundSyncService.wanted(compose.activity));compose.activityRule.scenario.recreate();compose.waitUntil(5000){BackgroundSyncService.running.value}
  Assert.assertTrue(compose.activity.getSystemService(NotificationManager::class.java).activeNotifications.any{it.id==BackgroundSyncService.NOTIFICATION_ID})
 }
 @Test fun explicitStopStaysStopped(){
  start();compose.runOnUiThread{BackgroundSyncService.stop(compose.activity)};compose.waitUntil(5000){!BackgroundSyncService.running.value}
  compose.activityRule.scenario.recreate();compose.waitForIdle();Assert.assertFalse(BackgroundSyncService.running.value);Assert.assertFalse(BackgroundSyncService.wanted(compose.activity))
 }
 @Test fun refreshesOneNotificationOnReopen(){
  start();compose.activityRule.scenario.recreate();compose.waitUntil(5000){Diagnostics.report(compose.activity).contains("SERVICE_REFRESHED")}
  Assert.assertEquals(1,compose.activity.getSystemService(NotificationManager::class.java).activeNotifications.count{it.id==BackgroundSyncService.NOTIFICATION_ID})
 }
 @After fun stop(){compose.runOnUiThread{BackgroundSyncService.stop(compose.activity)}}
}
