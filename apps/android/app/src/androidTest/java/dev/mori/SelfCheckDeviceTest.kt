package dev.mori
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.core.app.ActivityScenario
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import java.io.File
@RunWith(AndroidJUnit4::class)
class SelfCheckDeviceTest {
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 @Before fun prepare(){SelfCheck.cancel();val uri=i.context.assets.open("discovery-pair.txt").bufferedReader().use{it.readText()};Bridge.save(c,uri);SelfCheck.backendFactory={ctx,active->NativeCheckBackend(ctx,active,setOf("10.0.2.2"),32650)}}
 @After fun clean(){SelfCheck.cancel();SelfCheck.backendFactory={ctx,active->NativeCheckBackend(ctx,active)};Bridge.forget(c)}
 private fun done(){val end=android.os.SystemClock.elapsedRealtime()+15000;while(SelfCheck.state.value.running&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(50);assertFalse("selfcheck timed out",SelfCheck.state.value.running)}
 private fun screenshot(name:String){val folder=File(c.getExternalFilesDir(null),"selfcheck-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{bmp->File(folder,name).outputStream().use{bmp.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
 @Test fun actualUdpTlsThenHumanConfirmation(){val original=Bridge.config(c);SelfCheck.start(c);done();assertTrue(SelfCheck.state.value.awaiting);assertFalse(SelfCheck.state.value.passed);assertEquals(original,Bridge.config(c));SelfCheck.confirm(false);assertEquals(CheckMark.PASS,SelfCheck.state.value.rows[2].mark);assertEquals(CheckMark.FAIL,SelfCheck.state.value.rows[3].mark);SelfCheck.start(c);done();assertTrue(SelfCheck.state.value.awaiting);SelfCheck.cancel();assertFalse(SelfCheck.state.value.awaiting);SelfCheck.confirm(true);assertFalse(SelfCheck.state.value.passed)}
 @Test fun failedBroadcastIsNotHiddenByWorkingFixedAddress(){val original=Bridge.config(c);SelfCheck.backendFactory={ctx,active->NativeCheckBackend(ctx,active,emptySet(),32650)};SelfCheck.start(c);done();val result=SelfCheck.state.value;assertEquals(CheckMark.FAIL,result.rows[0].mark);assertTrue(result.rows[0].detail.contains("固定地址可以连接"));assertEquals(CheckMark.PENDING,result.rows[2].mark);assertEquals(original,Bridge.config(c))}
 @Test fun cancelledRunCannotOverwriteNewState(){val entered=java.util.concurrent.CountDownLatch(1);val release=java.util.concurrent.CountDownLatch(1);var sends=0;SelfCheck.backendFactory={_,_->object:CheckBackend<PairConfig>{override fun discover():List<PairConfig>{entered.countDown();release.await(5,java.util.concurrent.TimeUnit.SECONDS);return listOf(Bridge.config(c))};override fun authenticate(peer:PairConfig){};override fun send(peer:PairConfig){sends++}}};SelfCheck.start(c);assertTrue(entered.await(3,java.util.concurrent.TimeUnit.SECONDS));SelfCheck.cancel();release.countDown();Thread.sleep(250);assertTrue(SelfCheck.state.value.cancelled);assertEquals(0,sends);assertFalse(SelfCheck.state.value.passed)}
 @Test fun nativePageShowsConfirmationAndFailureRecovery(){val device=UiDevice.getInstance(i);ActivityScenario.launch(SelfCheckActivity::class.java).use{scenario->
   assertTrue(device.wait(Until.hasObject(By.text("连接自检")),5000));done();assertTrue(SelfCheck.state.value.awaiting);i.waitForIdleSync();Thread.sleep(250);screenshot("awaiting.png")
   var seen=device.findObject(By.text("看到了"));if(seen==null){device.findObject(By.scrollable(true))?.scroll(Direction.DOWN,.6f);seen=device.wait(Until.findObject(By.text("看到了")),2000)};assertNotNull(seen);seen.click();assertTrue(SelfCheck.state.value.passed);i.waitForIdleSync();Thread.sleep(200);screenshot("passed.png")
   SelfCheck.backendFactory={ctx,active->NativeCheckBackend(ctx,active,emptySet(),32650)};SelfCheck.start(c);done();assertEquals(CheckMark.FAIL,SelfCheck.state.value.rows[0].mark);device.findObject(By.scrollable(true))?.scroll(Direction.UP,1f);i.waitForIdleSync();Thread.sleep(250);screenshot("discovery-failed.png")
  }}
}
