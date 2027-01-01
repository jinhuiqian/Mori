package dev.mori
import android.content.Intent
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.UiDevice
import org.junit.*
import org.junit.Assert.*
import java.io.File
class QuickProjectionLifecycleTest {
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 @After fun restore(){i.runOnMainSync{MirrorService.state.value=MirrorStatus();Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText())}}
 private fun check(quick:Boolean,paired:Boolean,active:Boolean,finishes:Boolean){
  UiDevice.getInstance(i).executeShellCommand("am start -W -f 0x14000000 -n dev.mori/.MainActivity")
  val a=i.startActivitySync(Intent(c,CompanionActivity::class.java).putExtra("quick",quick).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) as CompanionActivity
  try{i.runOnMainSync{if(paired)Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText())else Bridge.forget(c);MirrorService.state.value=MirrorStatus(active=active);val resume=CompanionActivity::class.java.getDeclaredMethod("requestProjection");resume.isAccessible=true;resume.invoke(a);assertEquals(finishes,a.isFinishing)}}finally{i.runOnMainSync{a.finish()}}
 }
 @Test fun pairingLostAfterPermissionFinishesQuickFlow(){check(true,false,false,true)}
 @Test fun sessionAlreadyStartedFinishesQuickFlow(){check(true,true,true,true)}
 @Test fun settingsContextIsKeptForConnectionRepair(){check(false,false,false,false)}
}
