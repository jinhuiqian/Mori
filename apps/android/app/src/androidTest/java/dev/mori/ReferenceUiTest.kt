package dev.mori
import android.Manifest
import android.net.Uri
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
class ReferenceUiTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 @Test fun nativeLayoutAndSettings(){val i=InstrumentationRegistry.getInstrumentation();val c=i.targetContext;val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");val samples=JSONArray();val coast=File(c.getExternalFilesDir(null),"coast.png");for(n in 0..8){val image=n%3==0;val name=if(image)"海岸$n.png"else if(n%3==1)"计划$n.pdf"else "说明$n.docx";val file=if(image)coast else File(c.filesDir,name).apply{writeText("fixture")};samples.put(JSONObject().put("id","style-$n").put("name",name).put("uri",Uri.fromFile(file)).put("hash","").put("size",file.length()).put("at",System.currentTimeMillis()))};c.getSharedPreferences("received_files",0).edit().putString("items",samples.toString()).commit();FileReceiveManager.load(c)
  fun shot(name:String){val folder=File(c.getExternalFilesDir(null),"reference-native").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{bitmap->File(folder,name).outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
  ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("home")};Thread.sleep(2000);scenario.onActivity{println("BARS light appearance=${it.window.insetsController?.systemBarsAppearance} flags=${it.window.decorView.systemUiVisibility} nav=${androidx.core.view.WindowCompat.getInsetsController(it.window,it.window.decorView).isAppearanceLightNavigationBars}")};assertFalse("no bottom notification destination",device.hasObject(By.text("通知")));assertFalse("no redundant File title",device.hasObject(By.text("文件")));assertTrue(device.hasObject(By.desc("设置")));shot("phone-home-light.png");run{val file=device.findObject(By.descContains("计划4.pdf"))?:device.findObject(By.descContains("计划1.pdf"));assertNotNull("file tile exposes full name",file);file.longClick();assertTrue("long press retains file operations",device.wait(Until.hasObject(By.text("删除文件")),3000));device.pressBack();assertTrue(device.wait(Until.hasObject(By.text("已接收")),3000))};device.findObject(By.desc("设置")).click();assertTrue(device.wait(Until.hasObject(By.text("消息提醒")),3000));shot("phone-settings-light.png");device.pressBack();assertTrue(device.wait(Until.hasObject(By.text("已接收")),3000))}
 }
}
