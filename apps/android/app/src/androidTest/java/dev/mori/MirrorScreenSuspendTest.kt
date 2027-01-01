package dev.mori

import android.Manifest
import android.app.NotificationManager
import android.content.ComponentName
import android.content.Intent
import android.content.SharedPreferences
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import java.io.File
import java.net.Socket

/** Real MediaProjection/codec/service against a loopback-only synthetic TLS peer.
 * Run only on the task's isolated API36 AVD; no encoded payload is persisted. */
class MirrorScreenSuspendTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECORD_AUDIO)
 private val i get()=InstrumentationRegistry.getInstrumentation()
 private val c get()=i.targetContext
 private val d get()=UiDevice.getInstance(i)
 private fun waitFor(label:String,timeout:Long=20000,check:()->Boolean){val end=SystemClock.elapsedRealtime()+timeout;while(SystemClock.elapsedRealtime()<end){if(check())return;Thread.sleep(80)};assertTrue("$label; mirror=${MirrorService.state.value}",check())}
 private fun status()=Socket("10.0.2.2",43179).use{s->s.soTimeout=3000;s.outputStream.write("status\n".toByteArray());JSONObject(s.inputStream.bufferedReader().readLine())}
 private fun restore(p:SharedPreferences,values:Map<String,*>){val e=p.edit().clear();values.forEach{(k,v)->when(v){is String->e.putString(k,v);is Boolean->e.putBoolean(k,v);is Int->e.putInt(k,v);is Long->e.putLong(k,v);is Float->e.putFloat(k,v);is Set<*>->e.putStringSet(k,v.filterIsInstance<String>().toSet())}};check(e.commit())}
 private fun consent(){val button=d.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button1")),8000);assertNotNull("system screen-share consent is visible",button);button!!.click()}
 private fun notificationConsent(){
  d.openNotification();val title=d.wait(Until.findObject(By.text("投屏已暂停，电脑窗口保持连接")),8000)
  assertNotNull("paused projection notification remains visible",title);title!!.click()
 }
 private fun codecOwners()=Thread.getAllStackTraces().keys.count{it.name=="Mori.CodecOutput"&&it.isAlive}

 @Test fun lockRetainsTransportAndRegrantResumesWithinTheSameSession(){
  val prefs=c.getSharedPreferences("bridge",0);val old=prefs.all.toMap()
  val background=c.getSharedPreferences("background",0);val oldBackground=background.all.toMap()
  val companion=c.getSharedPreferences("companion",0);val oldCompanion=companion.all.toMap()
  val report=JSONArray()
  try{
   d.wakeUp();d.executeShellCommand("wm dismiss-keyguard")
   i.runOnMainSync{MirrorService.stop(c);BackgroundSyncService.stop(c);CompanionLink.stop();DevicePresence.stop()}
   Thread.sleep(250)
   background.edit().putBoolean("enabled",false).commit();companion.edit().putBoolean("audioAsked",true).commit()
   val fixture=File(c.getExternalFilesDir(null),"mirror-screen-fixture.txt").readText()
   i.runOnMainSync{prefs.edit().remove("devices").commit();Bridge.save(c,fixture)}
   c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.CompanionFixtureActivity")).putExtra("animate",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
   c.startActivity(MirrorConsent(transferPeer(c),Bridge.presentationGeneration.get(),false).attach(Intent(c,CompanionActivity::class.java)).putExtra("mirror",true).putExtra("quick",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
   consent();waitFor("initial encoder and TLS video are active"){MirrorService.state.value.active&&status().optInt("frames")>=5}
   val original=MirrorService.current;assertNotNull(original)
   repeat(3){cycle->
    val before=status();val generation=before.getInt("generation")
    d.sleep();waitFor("sleep keeps source service active and black"){MirrorService.state.value.active&&MirrorService.state.value.suspended&&status().optInt("suspensions")>before.getInt("suspensions")}
    waitFor("sleep releases codec output owner"){codecOwners()==0}
    // This AVD has no secure credential and may retain projection naturally.
    // Exercise the actual stop callback too, without pretending an API level
    // alone guarantees a lock-screen revocation on every device configuration.
    if(cycle>0){i.runOnMainSync{val field=MirrorService::class.java.getDeclaredField("projection").apply{isAccessible=true};(field.get(original) as? android.media.projection.MediaProjection)?.stop()};waitFor("stopped projection stays connected and requests fresh consent"){MirrorService.state.value.needsConsent}}
    // Longer than Windows' per-packet 12s deadline; source heartbeats retain it.
    Thread.sleep(if(cycle==0)14000 else 500)
    val black=status();assertTrue(black.getBoolean("connected"));assertEquals(1,black.getInt("sessions"));assertEquals(0,black.getInt("closed"));assertSame(original,MirrorService.current)
    if(cycle==0){assertTrue("black screen retains production reader heartbeats",black.getInt("heartbeats")>=5);assertTrue("packet gaps stay within the production deadline",black.getLong("maxGapMs")<12000)}
    d.wakeUp();d.executeShellCommand("wm dismiss-keyguard")
    if(cycle>0||MirrorService.state.value.needsConsent){
     val notification=c.getSystemService(NotificationManager::class.java).activeNotifications.single{it.id==420}.notification
     assertTrue(notification.actions.any{it.title.toString()=="恢复投屏"})
     if(cycle==1){notificationConsent();assertNotNull(d.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button1")),8000));d.pressBack();Thread.sleep(400);assertTrue(MirrorService.state.value.active&&MirrorService.state.value.needsConsent);assertTrue(status().getBoolean("connected"))}
     notificationConsent();consent()
    }
    waitFor("fresh generation resumes over original TLS session"){val s=status();!MirrorService.state.value.suspended&&s.optInt("generation")>generation&&s.optInt("frames")>black.getInt("frames")+5}
    assertSame(original,MirrorService.current);assertEquals(1,status().getInt("sessions"));assertEquals(1,codecOwners())
    report.put(JSONObject().put("cycle",cycle).put("injectedProjectionStop",cycle>0).put("beforeGeneration",generation).put("black",black).put("resumed",status()))
   }
   val end=c.getSystemService(NotificationManager::class.java).activeNotifications.single{it.id==420}.notification.actions.single{it.title.toString()=="结束投屏"}
   end.actionIntent.send();waitFor("explicit stop still releases service and connection"){!MirrorService.state.value.active&&codecOwners()==0&&status().optInt("closed")==1}
   File(c.getExternalFilesDir(null),"mirror-screen-suspend-proof.json").writeText(JSONObject().put("api",android.os.Build.VERSION.SDK_INT).put("cycles",report).put("final",status()).put("scope","Actual power cycle and automatic resume; two actual MediaProjection.stop callbacks injected while asleep for revoked-consent branch, actual encoder/service/notification consent and production reader. Isolated AVD without secure credential; no physical/OEM lock-screen acceptance").toString(2))
  }finally{
   d.wakeUp();d.executeShellCommand("wm dismiss-keyguard")
   i.runOnMainSync{MirrorService.stop(c);BackgroundSyncService.stop(c);CompanionLink.stop();DevicePresence.stop()};Thread.sleep(300)
   restore(prefs,old);restore(background,oldBackground);restore(companion,oldCompanion);RememberedComputers.load(c)
  }
 }
}
