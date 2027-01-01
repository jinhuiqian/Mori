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
class BrandUiTest {
 @get:Rule val permission=androidx.test.rule.GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS,android.Manifest.permission.RECEIVE_SMS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun iconProof(){val drawable=c.packageManager.getApplicationIcon(c.packageName);val bitmap=android.graphics.Bitmap.createBitmap(192,192,android.graphics.Bitmap.Config.ARGB_8888);drawable.setBounds(0,0,192,192);drawable.draw(android.graphics.Canvas(bitmap));var count=0;var sumX=0L;var sumY=0L;var minX=192;var maxX=0;for(y in 0 until 192)for(x in 0 until 192){val color=bitmap.getPixel(x,y);if(android.graphics.Color.alpha(color)>235&&android.graphics.Color.red(color)>235&&android.graphics.Color.green(color)>235&&android.graphics.Color.blue(color)>235){count++;sumX+=x;sumY+=y;minX=minOf(minX,x);maxX=maxOf(maxX,x)}};assertTrue(count>0);assertTrue(kotlin.math.abs(sumX.toDouble()/count-95.5)<3);assertTrue(kotlin.math.abs(sumY.toDouble()/count-95.5)<3);assertTrue((maxX-minX).toDouble()/192 in 0.58..0.70);val folder=File(c.getExternalFilesDir(null),"brand-qa").apply{mkdirs()};File(folder,"android-launcher-icon.png").outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}
 private fun shot(name:String){val folder=File(c.getExternalFilesDir(null),"brand-qa").apply{mkdirs()};i.waitForIdleSync();Thread.sleep(300);i.uiAutomation.takeScreenshot().let{bmp->File(folder,name).outputStream().use{bmp.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
 private fun text(value:String)=UiDevice.getInstance(i).wait(Until.findObject(By.text(value)),5000)?:throw AssertionError("Missing $value")
 @Test fun homeThemesAndSettingsStayFunctional(){
  assertFalse(c.packageManager.getPackageInfo(c.packageName,android.content.pm.PackageManager.GET_PERMISSIONS).requestedPermissions?.contains(android.Manifest.permission.CAMERA)==true);val uri=i.context.assets.open("brand-pair.txt").bufferedReader().use{it.readText()};Bridge.save(c,uri);assertTrue(Bridge.send(c,ping=true))
  try{ActivityScenario.launch(MainActivity::class.java).use{scenario->text("Mori");scenario.onActivity{BackgroundSyncService.start(it)};val ready=android.os.SystemClock.elapsedRealtime()+5000;while(!BackgroundSyncService.running.value&&android.os.SystemClock.elapsedRealtime()<ready)Thread.sleep(50);assertTrue(BackgroundSyncService.running.value);val notice=c.getSystemService(android.app.NotificationManager::class.java).activeNotifications.first{it.id==BackgroundSyncService.NOTIFICATION_ID}.notification;assertEquals(android.graphics.drawable.Icon.TYPE_BITMAP,notice.smallIcon.type);assertNotNull(notice.getLargeIcon());val statusIcon=notice.smallIcon.loadDrawable(c)!!;val statusBitmap=android.graphics.Bitmap.createBitmap(96,96,android.graphics.Bitmap.Config.ARGB_8888);statusIcon.setBounds(0,0,96,96);statusIcon.draw(android.graphics.Canvas(statusBitmap));File(c.getExternalFilesDir(null),"brand-qa").mkdirs();File(c.getExternalFilesDir(null),"brand-qa/android-status-icon.png").outputStream().use{statusBitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)};UiDevice.getInstance(i).openNotification();text("验证码同步已开启");shot("android-notification.png");UiDevice.getInstance(i).pressBack();val connected=android.os.SystemClock.elapsedRealtime()+5000;while(PeerConnector.state.value.title!="已连接电脑"&&android.os.SystemClock.elapsedRealtime()<connected)Thread.sleep(50);assertEquals("已连接电脑",PeerConnector.state.value.title);text("已连接电脑");shot("android-home-light.png");iconProof();assertNull(UiDevice.getInstance(i).findObject(By.text("发送模拟验证码")));assertNull(UiDevice.getInstance(i).findObject(By.text("一键自检")))
   val toggle=UiDevice.getInstance(i).findObject(By.desc("验证码同步"));assertNotNull(toggle);toggle.click();val stopped=android.os.SystemClock.elapsedRealtime()+5000;while(BackgroundSyncService.running.value&&android.os.SystemClock.elapsedRealtime()<stopped)Thread.sleep(50);assertFalse(BackgroundSyncService.running.value);shot("android-switch-off.png")
   scenario.onActivity{it.testNavigate("settings")};text("设置");assertNull(UiDevice.getInstance(i).findObject(By.text("关于")));assertNull(UiDevice.getInstance(i).findObject(By.text("诊断信息")));assertEquals(1,UiDevice.getInstance(i).findObjects(By.text("软件更新")).size);shot("android-settings-light.png");assertNull(UiDevice.getInstance(i).findObject(By.text("主题")))
   scenario.onActivity{it.testNavigate("permissions")};text("后台与权限");shot("android-permissions.png")
   scenario.onActivity{it.testNavigate("pair")};i.waitForIdleSync();assertNull(UiDevice.getInstance(i).findObject(By.text("扫码连接")));shot("android-pair.png")
   i.runOnMainSync{Bridge.forget(c)};scenario.onActivity{it.testNavigate("home")};text("连接你的电脑");shot("android-unpaired.png");assertNotNull(text("连接电脑"))
  }}finally{BackgroundSyncService.stop(c);Bridge.forget(c)}
 }
}
