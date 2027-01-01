package dev.mori
import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.UiDevice
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import java.io.File
import java.net.Socket
import org.json.JSONObject
@RunWith(AndroidJUnit4::class)
class MessagesDeviceTest {
 @get:Rule val permission=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun command(value:String):String=Socket("10.0.2.2",32658).use{s->s.soTimeout=4000;s.getOutputStream().write((value+"\n").toByteArray());s.getInputStream().bufferedReader().readLine()}
 private fun waitFor(label:String,test:()->Boolean){val end=android.os.SystemClock.elapsedRealtime()+15000;while(!test()&&android.os.SystemClock.elapsedRealtime()<end)Thread.sleep(100);assertTrue(label,test())}
 private fun capture(name:String){val dir=File(c.getExternalFilesDir(null),"messages-qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{bitmap->File(dir,name).outputStream().use{bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}}
 @Test fun darkAppearance(){
  ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("message-settings")};Thread.sleep(2500);capture("phone-settings-light.png");scenario.onActivity{it.testNavigate("home")};Thread.sleep(2000);capture("phone-files-light.png")}
 }
 @Test fun codexRoundTrip(){
  val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard")
  i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"messages-pair.txt").readText());c.getSharedPreferences("messages",0).edit().clear().commit();c.getSharedPreferences("codex-receipts",0).edit().clear().commit();BackgroundSyncService.start(c)}
  try{
   waitFor("companion connected"){CompanionLink.state.value.connected}
   assertTrue("question sound defaults on",CodexMessages.sound(c,"question"));assertTrue("complete sound defaults on",CodexMessages.sound(c,"complete"))
   command("question");waitFor("first notice"){CodexMessages.items.value.size==1};command("lock");Thread.sleep(3500);waitFor("companion reconnects while desktop locked"){CompanionLink.state.value.connected};command("complete");waitFor("both notifications reached phone"){CodexMessages.items.value.size==2};waitFor("delivery acknowledgements clear outbox"){JSONObject(command("status")).getInt("pending")==0}
   val nm=c.getSystemService(NotificationManager::class.java);val active=nm.activeNotifications.filter{it.id==611};assertEquals(2,active.size);assertTrue(active.all{nm.getNotificationChannel(it.notification.channelId).sound!=null});command("question");Thread.sleep(600);assertEquals("duplicate remains single",2,CodexMessages.items.value.size)
   command("windows");waitFor("Windows notification forwarded"){CodexMessages.items.value.size==3};val desktop=nm.activeNotifications.single{it.tag=="9".repeat(64)};assertEquals("通知测试标题",desktop.notification.extras.getString("android.title"));assertEquals("来自 Windows 通知中心的摘要",desktop.notification.extras.getCharSequence("android.text").toString());waitFor("Windows notification ACK clears outbox"){JSONObject(command("status")).getInt("pending")==0}
   command("unlock");ActivityScenario.launch(MainActivity::class.java).use{scenario->Thread.sleep(900);capture("phone-files.png");scenario.onActivity{it.testNavigate("messages")};Thread.sleep(450);capture("phone-messages.png");scenario.onActivity{it.testNavigate("message-settings")};Thread.sleep(450);capture("phone-settings.png")}
   device.openNotification();Thread.sleep(450);capture("phone-notifications.png");device.pressBack()
  }finally{i.runOnMainSync{BackgroundSyncService.stop(c);CodexMessages.clear(c)}}
 }
}
