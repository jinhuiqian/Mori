package dev.mori
import android.Manifest
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.net.Uri
import androidx.activity.ComponentActivity
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.json.*
import java.io.File

@RunWith(AndroidJUnit4::class)
class MoriNativeTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 @After fun restoreDevice(){
  val device=UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
  device.executeShellCommand("settings put system font_scale 1.0")
  device.executeShellCommand("cmd uimode night no")
  device.setOrientationNatural();device.unfreezeRotation()
 }
 @Test fun nativeLayoutAndSettings(){
  val i=InstrumentationRegistry.getInstrumentation();val c=i.targetContext
  val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard")
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,"mori://pair?host=10.0.2.2&port=42699&pin=${"AB".repeat(32)}&token=${"CD".repeat(32)}")}
  val samples=JSONArray();val coast=File(c.getExternalFilesDir(null),"coast.png")
  for(n in 0..8){
   val image=n%3==0;val name=if(image)"海岸$n.png"else if(n%3==1)"计划$n.pdf"else "说明$n.docx"
   val file=if(image)coast else File(c.filesDir,name).apply{writeText("fixture")}
   samples.put(JSONObject().put("id","style-$n").put("name",name).put("uri",Uri.fromFile(file)).put("hash","").put("size",file.length()).put("at",System.currentTimeMillis()))
  }
  c.getSharedPreferences("received_files",0).edit().putString("items",samples.toString()).commit();FileReceiveManager.load(c)
  fun shot(name:String){
   i.waitForIdleSync();Thread.sleep(550)
   val folder=File(c.getExternalFilesDir(null),"mori-native").apply{mkdirs()}
   i.uiAutomation.takeScreenshot().let{bitmap->File(folder,name).outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}
  }
  fun <T:ComponentActivity> assertWhite(scenario:ActivityScenario<T>){
   i.waitForIdleSync();Thread.sleep(300)
   scenario.onActivity{activity->
    assertEquals("white window",Color.WHITE,(activity.window.decorView.background as? ColorDrawable)?.color)
    val bars=androidx.core.view.WindowCompat.getInsetsController(activity.window,activity.window.decorView)
    assertTrue("dark status icons on white",bars.isAppearanceLightStatusBars)
    assertTrue("dark navigation icons on white",bars.isAppearanceLightNavigationBars)
   }
  }
  device.executeShellCommand("cmd uimode night yes")
  for(legacy in listOf("dark","system")){
   c.getSharedPreferences("appearance",0).edit().putString("mode",legacy).commit()
   ActivityScenario.launch(MainActivity::class.java).use{scenario->
    Thread.sleep(1800);assertWhite(scenario)

    assertFalse("obsolete preference retired",c.getSharedPreferences("appearance",0).contains("mode"))
    assertFalse("no bottom notification destination",device.hasObject(By.text("通知")))
    assertEquals("one file destination",1,device.findObjects(By.text("文件")).size)
    assertTrue(device.hasObject(By.desc("设置")))
    shot("phone-home-legacy-$legacy.png")
    if(legacy=="dark"){
     val file=device.findObject(By.descContains("计划4.pdf"))?:device.findObject(By.descContains("计划1.pdf"))
     assertNotNull("file tile exposes full name",file);file.longClick()
     assertTrue("long press retains file operations",device.wait(Until.hasObject(By.text("删除文件")),3000))
     device.pressBack();assertTrue(device.wait(Until.hasObject(By.text("已接收")),3000))
    }
    device.findObject(By.desc("设置")).click()
    assertTrue(device.wait(Until.hasObject(By.text("消息提醒")),3000))
    assertFalse("appearance entry removed",device.hasObject(By.text("外观")))
    for(label in listOf("浅色","深色","跟随系统"))assertFalse("theme choice removed: $label",device.hasObject(By.text(label)))
    assertWhite(scenario);shot("phone-settings-legacy-$legacy.png")
    device.pressBack();assertTrue(device.wait(Until.hasObject(By.text("已接收")),3000))
    if(legacy=="system"){
     device.setOrientationLeft();Thread.sleep(900);assertWhite(scenario);shot("phone-landscape.png")
     device.setOrientationNatural();device.unfreezeRotation()
     device.executeShellCommand("settings put system font_scale 1.3");Thread.sleep(1000)
     assertWhite(scenario);shot("phone-large-text.png")
     device.executeShellCommand("settings put system font_scale 1.0")
    }
   }
  }
  ActivityScenario.launch(CompanionActivity::class.java).use{assertWhite(it);shot("phone-companion.png")}
  ActivityScenario.launch(PhoneLibraryActivity::class.java).use{assertWhite(it);shot("phone-library-permissions.png")}
  ActivityScenario.launch(UpdateActivity::class.java).use{assertWhite(it);shot("phone-update.png")}
  ActivityScenario.launch(SelfCheckActivity::class.java).use{assertWhite(it);shot("phone-selfcheck.png")}
 }
}
