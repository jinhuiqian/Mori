package dev.mori
import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.ComponentName
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.BitmapDrawable
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import java.io.File
@RunWith(AndroidJUnit4::class)
class NotificationIconTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private val manager get()=c.getSystemService(NotificationManager::class.java)
 private fun waitFor(label:String,test:()->Boolean){val end=android.os.SystemClock.elapsedRealtime()+12000;while(!test()&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(80);assertTrue(label,test())}
 private fun render(name:String,drawable:android.graphics.drawable.Drawable){val bitmap=Bitmap.createBitmap(192,192,Bitmap.Config.ARGB_8888);drawable.setBounds(0,0,192,192);drawable.draw(Canvas(bitmap));val dir=File(c.getExternalFilesDir(null),"notification-icon-qa").apply{mkdirs()};File(dir,name).outputStream().use{bitmap.compress(Bitmap.CompressFormat.PNG,100,it)}}
 @Before fun prepare(){BackgroundSyncService.stop(c);waitFor("stopped"){!BackgroundSyncService.running.value};Bridge.save(c,"mori://pair?host=10.0.2.2&port=42699&pin=${"AB".repeat(32)}&token=${"CD".repeat(32)}");Bridge.failure(BridgeFailure("TEST_ICON","fixture"));manager.createNotificationChannel(NotificationChannel("background_sync","后台验证码同步",NotificationManager.IMPORTANCE_LOW))}
 @After fun cleanup(){BackgroundSyncService.stop(c);Bridge.forget(c);manager.cancel(10)}
 @Test fun explicitIconSourcesAndLegacyNoticeReplacement(){
  val appInfo=c.packageManager.getApplicationInfo(c.packageName,0);assertEquals(R.drawable.mori_app_icon,appInfo.icon);val appIcon=c.resources.getDrawable(appInfo.icon,c.theme);assertTrue(appIcon is BitmapDrawable);render("application-source.png",appIcon)
  val launcher=c.packageManager.getActivityInfo(ComponentName(c,MainActivity::class.java),0);assertEquals(R.mipmap.mori_launcher,launcher.iconResource);val launcherIcon=c.resources.getDrawable(launcher.iconResource,c.theme);assertTrue(launcherIcon is AdaptiveIconDrawable);render("launcher.png",launcherIcon)
  val service=c.packageManager.getServiceInfo(ComponentName(c,BackgroundSyncService::class.java),0);assertEquals(appInfo.icon,service.iconResource)
  val importance=manager.getNotificationChannel("background_sync").importance
  ActivityScenario.launch(MainActivity::class.java).use{scenario->
   manager.notify(10,Notification.Builder(c,"background_sync").setSmallIcon(android.R.drawable.sym_def_app_icon).setContentTitle("Legacy fixture").build());waitFor("legacy notice present"){manager.activeNotifications.any{it.id==10}}
   scenario.onActivity{BackgroundSyncService.start(it)}
   waitFor("new notice replaces old"){manager.activeNotifications.any{it.id==BackgroundSyncService.NOTIFICATION_ID}&&manager.activeNotifications.none{it.id==10}}
   val notice=manager.activeNotifications.first{it.id==BackgroundSyncService.NOTIFICATION_ID}.notification
   assertEquals(android.graphics.drawable.Icon.TYPE_BITMAP,notice.smallIcon.type);assertTrue(notice.smallIcon.loadDrawable(c) is BitmapDrawable);render("small-icon.png",notice.smallIcon.loadDrawable(c)!!)
   @Suppress("DEPRECATION") val origin=notice.extras.getParcelable<android.content.pm.ApplicationInfo>("android.appInfo");if(origin!=null)assertEquals(appInfo.icon,origin.icon)
   scenario.onActivity{BackgroundSyncService.restoreOnOpen(it)};waitFor("refresh recorded"){Diagnostics.report(c).contains("SERVICE_REFRESHED")};assertEquals(1,manager.activeNotifications.count{it.id==BackgroundSyncService.NOTIFICATION_ID});assertEquals(importance,manager.getNotificationChannel("background_sync").importance)
   val device=UiDevice.getInstance(i);device.openNotification();assertTrue(device.wait(Until.hasObject(By.text("设备同步已开启")),5000));Thread.sleep(300);val dir=File(c.getExternalFilesDir(null),"notification-icon-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{bitmap->File(dir,"notification.png").outputStream().use{bitmap.compress(Bitmap.CompressFormat.PNG,100,it)}};device.pressBack()
  }
 }
}
