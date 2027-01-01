package dev.mori
import android.Manifest
import android.app.*
import android.content.Intent
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.core.app.ActivityScenario
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters
import org.json.JSONObject
import java.io.File
@RunWith(AndroidJUnit4::class) @FixMethodOrder(MethodSorters.NAME_ASCENDING)
class AlertDeviceTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext;private val nm get()=c.getSystemService(NotificationManager::class.java)
 private fun capture(name:String){val dir=File(c.getExternalFilesDir(null),"alerts-qa").apply{mkdirs()};UiDevice.getInstance(i).takeScreenshot(File(dir,name))}
 private fun home(){val d=UiDevice.getInstance(i);d.wakeUp();d.executeShellCommand("wm dismiss-keyguard");d.pressHome();Thread.sleep(700)}
 @Test fun aChannelMigration(){val silent=AlertChannels.codex(c,"windows",false);assertEquals(NotificationManager.IMPORTANCE_HIGH,nm.getNotificationChannel(silent).importance);assertNull(nm.getNotificationChannel(silent).sound);nm.createNotificationChannel(NotificationChannel("codex_complete_sound","blocked legacy",NotificationManager.IMPORTANCE_NONE));assertEquals(NotificationManager.IMPORTANCE_NONE,nm.getNotificationChannel(AlertChannels.codex(c,"complete",true)).importance)}
 @Test fun bCodexActuallyShowsBanner(){home();c.getSharedPreferences("messages",0).edit().putBoolean("codex",true).putBoolean("sound_windows",true).commit();val id="D".repeat(64);c.getSharedPreferences("codex-receipts",0).edit().clear().commit();val item=JSONObject().put("id",id).put("type","windows").put("at",System.currentTimeMillis()).put("title","Codex 有提问").put("body","横幅验证：请确认任务方向");assertEquals("shown",CodexMessages.receiveStatus(c,item));val d=UiDevice.getInstance(i);assertTrue("Heads-up visible over launcher",d.wait(Until.hasObject(By.pkg("com.android.systemui").text("Codex 有提问")),4000));capture("codex-banner.png");assertEquals("duplicate",CodexMessages.receiveStatus(c,item));assertEquals(1,nm.activeNotifications.count{it.tag==id});nm.cancel(id,611);Thread.sleep(7000)}
 @Test fun cManualUpdateIsSilent(){nm.cancel(40);val code=UpdateManager.installed(c)+1;UpdateManager.accept(c,JSONObject().put("reason","update").put("release",JSONObject().put("packageName",c.packageName).put("versionCode",code).put("versionName","QA").put("sha256","A".repeat(64)).put("sizeBytes",100000)));assertEquals(code,UpdateManager.state.value.available?.versionCode);assertFalse(nm.activeNotifications.any{it.id==40})}
 @Test fun dSettingsAndLauncher(){ActivityScenario.launch(MainActivity::class.java).use{scenario->scenario.onActivity{it.testNavigate("message-settings")};Thread.sleep(1000);capture("message-settings-light.png");val channel=AlertChannels.activeCodex(c);scenario.onActivity{AlertChannels.settings(it,channel)};assertTrue(UiDevice.getInstance(i).wait(Until.hasObject(By.pkg("com.android.settings")),4000));val launch=c.packageManager.getLaunchIntentForPackage(c.packageName)!!;c.startActivity(launch);assertTrue(UiDevice.getInstance(i).wait(Until.hasObject(By.pkg(c.packageName).desc("设置")),5000))}}
 @Test fun eInstalledSourceCleanup(){val apk=UpdateManager.file(c).apply{parentFile!!.mkdirs();writeBytes(ByteArray(100000))};val metadata=File(c.cacheDir,"updates/latest.json");val info:(Long)->String={version->JSONObject().put("packageName",c.packageName).put("versionCode",version).put("versionName","QA").put("sha256","A".repeat(64)).put("sizeBytes",100000).toString()};c.getSharedPreferences("background",0).edit().putBoolean("enabled",false).commit();metadata.writeText(info(UpdateManager.installed(c)+1));UpgradeReceiver().onReceive(c,Intent(Intent.ACTION_MY_PACKAGE_REPLACED));assertTrue("Receiver keeps source for installer",apk.exists());UpdateManager.cleanupInstalled(c);assertTrue("Future update retained",apk.exists());metadata.writeText(info(UpdateManager.installed(c)));UpdateManager.cleanupInstalled(c);assertFalse(apk.exists());assertFalse(metadata.exists())}
}
