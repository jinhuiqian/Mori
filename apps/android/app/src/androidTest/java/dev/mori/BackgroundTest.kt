package dev.mori
import android.Manifest
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.*
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class BackgroundTest {
 @get:Rule val notification=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 @get:Rule val compose=createAndroidComposeRule<MainActivity>()
 private fun prepare(){
  val uri=InstrumentationRegistry.getInstrumentation().context.assets.open("interop-pair.txt").bufferedReader().use{it.readText()}
  val pair=PairConfig.parse(uri)
  compose.runOnUiThread{Bridge.save(compose.activity,uri.replace("host=${pair.host}","host=10.0.2.2"));Bridge.failure(BridgeFailure("TEST_RESTORE","restored"));Bridge.restore(compose.activity)}
  compose.runOnUiThread{compose.activity.testNavigate("home")}
  compose.runOnUiThread{BackgroundSyncService.start(compose.activity)}
  compose.waitUntil(5000){BackgroundSyncService.running.value}
 }
 @Test fun foregroundServiceStartsAndStops(){
  prepare();compose.onNodeWithContentDescription("验证码同步").assertIsOn()
  compose.onNodeWithContentDescription("验证码同步").performClick();compose.waitUntil(5000){!BackgroundSyncService.running.value}
 }
 @Test fun prepareForLockedSms(){
  compose.runOnUiThread{BackgroundSyncService.stop(compose.activity)};compose.waitUntil(5000){!BackgroundSyncService.running.value}
  prepare();Assert.assertTrue(Bridge.send(compose.activity,ping=true))
  val screenshot=InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
  java.io.File(compose.activity.getExternalFilesDir(null),"qa-background.png").outputStream().use{screenshot.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}
 }
}
