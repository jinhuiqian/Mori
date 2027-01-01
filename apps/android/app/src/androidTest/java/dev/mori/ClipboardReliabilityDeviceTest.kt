package dev.mori
import android.Manifest
import android.content.ClipData
import android.content.ClipboardManager
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.UiDevice
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith
import org.json.JSONObject
import java.io.File
import java.net.Socket
@RunWith(AndroidJUnit4::class) class ClipboardReliabilityDeviceTest{
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun rpc(cmd:String,fields:JSONObject=JSONObject()):JSONObject=Socket("10.0.2.2",32712).use{s->s.soTimeout=6000;s.getOutputStream().write((fields.put("cmd",cmd).toString()+"\n").toByteArray());val text=s.getInputStream().bufferedReader().readLine();if(text=="ok")JSONObject()else JSONObject(text)}
 private fun state()=rpc("state")
 private fun waitFor(label:String,check:()->Boolean){val until=android.os.SystemClock.elapsedRealtime()+10000;while(!check()&&android.os.SystemClock.elapsedRealtime()<until)Thread.sleep(50);assertTrue(label+" phone="+CompanionLink.state.value+" desktop="+state(),check())}
 private fun copy(text:String){i.runOnMainSync{c.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("test",text));CompanionLink.capture(c,"测试复制")}}
 @Test fun bidirectionalReceiptsBusyRecoveryAndNewestCopy(){val device=UiDevice.getInstance(i);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"clipboard-pair.txt").readText());check(ComputerAccess.set(c,ComputerAccess.CLIPBOARD,true));BackgroundSyncService.start(c)}
  ActivityScenario.launch(MainActivity::class.java).use{try{waitFor("paired"){CompanionLink.state.value.connected&&state().optBoolean("connected")};val received=CompanionLink.state.value.received;i.runOnMainSync{CompanionLink.testClipboardFailures=2};rpc("queue",JSONObject().put("text","desktop → phone busy recovery"));waitFor("phone write retry acknowledged"){CompanionLink.state.value.received==received+1&&state().optInt("sent")==1};i.runOnMainSync{assertEquals("desktop → phone busy recovery",c.getSystemService(ClipboardManager::class.java).primaryClip!!.getItemAt(0).text.toString())};Thread.sleep(1900);assertEquals("no duplicate phone writes",received+1,CompanionLink.state.value.received)
   rpc("fail",JSONObject().put("count",2));val sent=CompanionLink.state.value.sent;copy("phone → desktop busy recovery");waitFor("desktop write retry acknowledged"){state().optString("text")=="phone → desktop busy recovery"&&CompanionLink.state.value.sent==sent+1};assertEquals(1,state().getInt("received"))
   rpc("fail",JSONObject().put("count",20));copy("older pending value");Thread.sleep(150);rpc("fail",JSONObject().put("count",0));copy("newest phone copy");waitFor("newest copy wins"){state().optString("text")=="newest phone copy"&&CompanionLink.state.value.sent==sent+2};Thread.sleep(2000);assertEquals("old retry never overwrites newer text","newest phone copy",state().getString("text"));assertEquals("only two successful desktop writes",2,state().getInt("received"));rpc("fail",JSONObject().put("count",20));copy("abandoned old session");Thread.sleep(100);i.runOnMainSync{CompanionLink.restart(c)};rpc("fail",JSONObject().put("count",0));waitFor("reconnected"){CompanionLink.state.value.connected&&state().optBoolean("connected")};Thread.sleep(1800);assertEquals("old session is not replayed","newest phone copy",state().getString("text"));val beforeNew=CompanionLink.state.value.sent;copy("new session value");waitFor("new session remains usable"){state().optString("text")=="new session value"&&CompanionLink.state.value.sent==beforeNew+1};File(c.getExternalFilesDir(null),"clipboard-result.json").writeText(state().put("phoneReceived",CompanionLink.state.value.received).put("phoneSent",CompanionLink.state.value.sent).toString())
  }finally{CompanionLink.testClipboardFailures=0;i.runOnMainSync{BackgroundSyncService.stop(c);check(ComputerAccess.set(c,ComputerAccess.CLIPBOARD,false))}}}
 }
}
