package dev.mori
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.*
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class PairingUiTest {
 @get:Rule val name=org.junit.rules.TestName()
 @After fun screenshot(){val bitmap=androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot();val file=java.io.File(compose.activity.getExternalFilesDir(null),"qa-${name.methodName}.png");file.outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}
 @get:Rule val compose=createAndroidComposeRule<MainActivity>()
 private val valid="mori://pair?host=10.0.2.2&port=32641&pin="+"AB".repeat(32)+"&token="+"CD".repeat(32)
 @Before fun reset(){compose.runOnUiThread{BackgroundSyncService.stop(compose.activity);UpdateManager.stopWatch();Bridge.forget(compose.activity);compose.activity.testNavigate("home")};compose.waitUntil(5000){!BackgroundSyncService.running.value}}
 @Test fun unpairedCannotSend(){compose.onNodeWithText("连接你的电脑").assertIsDisplayed();compose.onNodeWithText("发送模拟验证码").assertDoesNotExist();compose.runOnUiThread{compose.activity.testNavigate("settings")};compose.onNodeWithText("诊断信息").assertDoesNotExist();compose.onNodeWithText("关于").assertDoesNotExist();compose.onNodeWithText("连接自检").assertIsDisplayed()}
 @Test fun invalidStoredEndpointIsRejected(){try{Bridge.save(compose.activity,valid.replace("10.0.2.2","198.18.0.1"));Assert.fail("invalid endpoint accepted")}catch(e:BridgeFailure){Assert.assertEquals("PAIR_NOT_LAN",e.code)};Assert.assertFalse(Bridge.paired(compose.activity))}
 @Test fun keystoreSurvivesReload(){compose.runOnUiThread{Bridge.save(compose.activity,valid);Assert.assertEquals("10.0.2.2",Bridge.config(compose.activity).host);Bridge.failure(BridgeFailure("TEST_RELOAD","reload"));Bridge.restore(compose.activity)};compose.waitUntil(5000){compose.onAllNodesWithText("等待电脑上线").fetchSemanticsNodes().isNotEmpty()};compose.onNodeWithText("等待电脑上线").assertIsDisplayed();compose.onNodeWithText("发送模拟验证码").assertDoesNotExist()}
 @Test fun invalidSavedDataCanRecoverWithoutReinstall(){compose.activity.getSharedPreferences("bridge",0).edit().putString("pair","broken").commit();Bridge.restore(compose.activity);Assert.assertEquals("PAIR_READ",Bridge.state.value.error);Bridge.save(compose.activity,valid);Assert.assertEquals("10.0.2.2",Bridge.config(compose.activity).host)}
}
