package dev.mori
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.core.app.ActivityScenario
import androidx.test.uiautomator.*
import androidx.lifecycle.Lifecycle
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.json.JSONObject
import java.io.File
import java.net.Socket
@RunWith(AndroidJUnit4::class)
class NearbyDeviceTest{
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val device get()=UiDevice.getInstance(i)
 private fun control(value:String):JSONObject=Socket("10.0.2.2",32651).use{it.soTimeout=3000;it.getOutputStream().write((value+"\n").toByteArray());JSONObject(it.getInputStream().bufferedReader().readLine())}
 private fun waitFor(label:String,condition:()->Boolean){val end=android.os.SystemClock.elapsedRealtime()+15000;while(!condition()&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(80);assertTrue(label,condition())}
 private fun text(value:String)=device.wait(Until.findObject(By.text(value)),10000)?:throw AssertionError("Missing $value")
 private fun shot(name:String){val folder=File(c.getExternalFilesDir(null),"nearby-qa").apply{mkdirs()};i.waitForIdleSync();Thread.sleep(250);i.uiAutomation.takeScreenshot().let{bitmap->File(folder,name).outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
 @Before fun before(){NearbyConnect.stop();BackgroundSyncService.stop(c);Bridge.forget(c);c.getSharedPreferences("setup",0).edit().putBoolean("completed",true).commit();NearbyConnect.discoveryOverride={NearbyConnect.discover(it,setOf("10.0.2.2"),32650)};control("close")}
 @After fun after(){NearbyConnect.stop();NearbyConnect.discoveryOverride=null;BackgroundSyncService.stop(c);Bridge.forget(c);control("close")}
 @Test fun firstPairWithoutQrAndThenSendOtp(){ActivityScenario.launch(MainActivity::class.java).use{scenario->
  text("连接电脑").click();Thread.sleep(2500);assertTrue(NearbyConnect.state.value.peers.isEmpty());assertFalse(Bridge.paired(c));control("open");text("Mori Test PC").click();waitFor("comparison ready"){NearbyConnect.state.value.phase=="confirm"};val comparison=NearbyConnect.state.value.comparison;assertEquals(control("snapshot").getString("comparison"),comparison);control("shot");shot("phone-confirm.png");
  assertTrue(control("approve "+comparison.replace(" ","")).getBoolean("ok"));Thread.sleep(1200);assertFalse("PC approval alone must not save",Bridge.paired(c));text("一致，连接").click();waitFor("pair saved"){Bridge.paired(c)&&Bridge.state.value.verified};text("已连接电脑");shot("phone-connected.png");assertTrue(Bridge.send(c,"123456","附近连接自检",true));assertFalse("completion closes discovery",control("snapshot").getBoolean("open"))
 }}
 @Test fun closingDesktopPageRejectsPendingPair(){control("open");ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("pair")};text("Mori Test PC").click();waitFor("comparison ready"){NearbyConnect.state.value.phase=="confirm"};control("close");waitFor("closed error"){NearbyConnect.state.value.phase=="error"};assertFalse(Bridge.paired(c));shot("phone-closed.png")}}
 @Test fun existingPairSurvivesCancelledReplacement(){val old="mori://pair?host=10.0.2.2&port=32649&pin=${"A".repeat(64)}&token=${"B".repeat(64)}";Bridge.save(c,old);Bridge.failure(BridgeFailure("TEST_OLD","old pair"));control("open");ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("pair")};text("Mori Test PC").click();waitFor("comparison ready"){NearbyConnect.state.value.phase=="confirm"};control("close");waitFor("closed error"){NearbyConnect.state.value.phase=="error"};assertEquals("A".repeat(64),Bridge.config(c).pin);assertEquals("B".repeat(64),Bridge.config(c).token)}}
 @Test fun stoppingPhoneCancelsPendingPair(){control("open");ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("pair")};text("Mori Test PC").click();waitFor("comparison ready"){NearbyConnect.state.value.phase=="confirm"};scenario.moveToState(Lifecycle.State.CREATED);waitFor("phone stopped"){NearbyConnect.state.value.phase=="idle"};waitFor("desktop pending cleared"){control("snapshot").isNull("sessionId")};assertFalse(Bridge.paired(c))}}
}
