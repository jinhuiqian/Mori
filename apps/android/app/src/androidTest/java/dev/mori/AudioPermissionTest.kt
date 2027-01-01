package dev.mori
import android.Manifest
import android.content.*
import android.app.UiAutomation
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import java.io.File
class AudioPermissionTest{
 @get:Rule val notifications=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS)
 @Test fun sharingTheScreenDoesNotRequestMicrophonePermission(){
  val i=InstrumentationRegistry.getInstrumentation()
  val c=i.targetContext
  val device=UiDevice.getInstance(i)
  i.runOnMainSync {
   Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText())
   c.getSharedPreferences("companion",0).edit().remove("audioAsked").commit()
   BackgroundSyncService.start(c)
  }
  try {
   val target=MirrorConsent(transferPeer(c),Bridge.presentationGeneration.get(),false)
   c.startActivity(target.attach(Intent(c,CompanionActivity::class.java))
       .putExtra("mirror",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
   val grant=device.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button1")),10000)
   assertNotNull("screen sharing consent is the first prompt",grant)
   assertFalse(c.getSharedPreferences("companion",0).getBoolean("audioAsked",false))
   grant.click()
   val until=android.os.SystemClock.elapsedRealtime()+15000
   while(!MirrorService.state.value.active&&android.os.SystemClock.elapsedRealtime()<until)Thread.sleep(100)
   assertTrue(MirrorService.state.value.active)
   assertFalse(MirrorService.current?.audioCapturing==true)
  } finally { i.runOnMainSync{MirrorService.stop(c);BackgroundSyncService.stop(c)} }
 }
}
