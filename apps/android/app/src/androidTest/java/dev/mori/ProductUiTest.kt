package dev.mori
import android.Manifest
import android.content.*
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import java.io.File
class ProductUiTest{
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECORD_AUDIO)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val d get()=UiDevice.getInstance(i)
 private fun capture(name:String){Thread.sleep(400);val dir=File(c.getExternalFilesDir(null),"product-qa").apply{mkdirs()};d.takeScreenshot(File(dir,"$name.png"))}
 @Before fun setup(){i.runOnMainSync{Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText());BackgroundSyncService.start(c)};d.executeShellCommand("am start -W -f 0x14000000 -n dev.mori/.MainActivity");assertTrue(d.wait(Until.hasObject(By.text("投屏")),6000))}
 @After fun finish(){i.runOnMainSync{MirrorService.stop(c);BackgroundSyncService.stop(c)}}
 @Test fun quickCastCancelStartAndStop(){capture("home-light");d.findObject(By.text("投屏")).click();val cancel=d.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button2")),5000);assertNotNull(cancel);capture("home-consent");cancel!!.click();assertTrue("cancel returns home",d.wait(Until.hasObject(By.text("投屏")),5000));assertFalse("no settings detour",d.hasObject(By.text("设备互通")));d.findObject(By.text("投屏")).click();val accept=d.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button1")),5000);assertNotNull(accept);accept!!.click();assertTrue("sharing action visible: "+MirrorService.state.value,d.wait(Until.hasObject(By.text("结束投屏")),7000));capture("home-sharing");d.findObject(By.text("结束投屏")).click();val returned=d.wait(Until.hasObject(By.text("投屏")),7000);if(!returned){println("AFTER_STOP "+MirrorService.state.value+" service="+(MirrorService.current!=null));capture("home-stop-failed")};assertTrue("stop returns home: "+MirrorService.state.value,returned);assertFalse(MirrorService.state.value.active)}
 @Test fun settingsOnlyKeepsRealControls(){c.startActivity(Intent(c,CompanionActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));assertTrue(d.wait(Until.hasObject(By.text("设备互通")),5000));assertTrue(d.hasObject(By.text("跨设备粘贴")));assertTrue(d.hasObject(By.text("允许电脑控制")));assertFalse(d.hasObject(By.text("发送当前剪贴板")));assertFalse(d.hasObject(By.textContains("尚未检测复制")));assertFalse(d.hasObject(By.text("开始投屏")));capture("settings-light")}
}
