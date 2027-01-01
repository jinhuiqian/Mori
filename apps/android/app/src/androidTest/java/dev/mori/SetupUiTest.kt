package dev.mori
import android.Manifest
import android.content.pm.PackageManager
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class SetupUiTest {
 @get:Rule val compose=createAndroidComposeRule<MainActivity>()
 private val device get()=UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
 private fun pair(){val uri=InstrumentationRegistry.getInstrumentation().context.assets.open("interop-pair.txt").bufferedReader().use{it.readText()};val p=PairConfig.parse(uri);Bridge.save(compose.activity,uri.replace("host=${p.host}","host=10.0.2.2"));Assert.assertTrue(Bridge.send(compose.activity,ping=true));compose.runOnUiThread{compose.activity.testNavigate("permissions")};compose.onNodeWithText("继续设置后台连接").performScrollTo().performClick()}
 private fun click(id:String){val button=device.wait(Until.findObject(By.res(id)),10000);Assert.assertNotNull("Missing system dialog button: $id",button);button.click()}
 @Test fun guidedPermissionsAndSkipGranted(){
  val sms=compose.activity.checkSelfPermission(Manifest.permission.RECEIVE_SMS)
  pair()
  click("com.android.permissioncontroller:id/permission_allow_button")
  compose.waitUntil(5000){compose.activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)==PackageManager.PERMISSION_GRANTED}
  click("android:id/button1")
  compose.waitUntil(10000){BackgroundSyncService.running.value}
  compose.onNodeWithText("后台连接已开启。").performScrollTo().assertIsDisplayed()
  compose.onNodeWithText("继续设置后台连接").assertDoesNotExist()
  Assert.assertEquals(sms,compose.activity.checkSelfPermission(Manifest.permission.RECEIVE_SMS))
  compose.waitForIdle();Assert.assertEquals("dev.mori",device.currentPackageName)
  screenshot("setup-complete")
 }
 @Test fun denialPausesWithoutRepeatedPrompts(){
  pair();click("com.android.permissioncontroller:id/permission_deny_button")
  compose.onNodeWithText("未允许通知",substring=true).performScrollTo().assertIsDisplayed()
  compose.onNodeWithText("继续设置后台连接").assertIsEnabled()
  Assert.assertFalse(BackgroundSyncService.running.value)
  Assert.assertEquals("dev.mori",device.currentPackageName)
  screenshot("setup-paused")
 }
 private fun screenshot(name:String){val image=InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot();java.io.File(compose.activity.getExternalFilesDir(null),"qa-$name.png").outputStream().use{image.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}
}
