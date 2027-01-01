package dev.mori
import android.Manifest
import android.content.Intent
import android.net.LinkAddress
import android.net.LinkProperties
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
import android.os.SystemClock
@RunWith(AndroidJUnit4::class)
class ReconnectDeviceTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECEIVE_SMS)
 private val i get()=InstrumentationRegistry.getInstrumentation();private val c get()=i.targetContext
 private fun rpc(cmd:String)=Socket("10.0.2.2",32719).use{s->s.soTimeout=5000;s.getOutputStream().write((cmd+"\n").toByteArray());JSONObject(s.getInputStream().bufferedReader().readLine())}
 private fun waitFor(label:String,timeout:Long=30000,test:()->Boolean){val start=SystemClock.elapsedRealtime();while(!test()&&SystemClock.elapsedRealtime()-start<timeout)Thread.sleep(100);val ok=test();if(!ok){val pm=c.getSystemService(android.os.PowerManager::class.java);val detail="verified=${Bridge.state.value.verified}, title=${Bridge.state.value.title}, companion=${CompanionLink.state.value.connected}, detail=${CompanionLink.connectionDebug()}, presence=${DevicePresence.online.value[RememberedComputers.active.value]}, wifi=${PeerNetworkMonitor.wifi(c)!=null}, service=${BackgroundSyncService.running.value}, interactive=${pm.isInteractive}, idle=${pm.isDeviceIdleMode}, exempt=${pm.isIgnoringBatteryOptimizations(c.packageName)}";File(c.getExternalFilesDir(null),"reconnect-failure.txt").writeText("$label $detail");assertTrue("$label $detail",ok)};File(c.getExternalFilesDir(null),"reconnect-results.txt").appendText("PASS $label ${SystemClock.elapsedRealtime()-start}ms\n")}
 private fun connected()=Bridge.state.value.verified&&CompanionLink.state.value.connected&&DevicePresence.online.value[RememberedComputers.active.value]==true
 @Test fun backgroundRestoresAfterDesktopAndWifiCycles(){val device=UiDevice.getInstance(i);val uri=File(c.getExternalFilesDir(null),"reconnect-pair.txt").readText();File(c.getExternalFilesDir(null),"reconnect-results.txt").writeText("")
  try{rpc("start");device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");c.startActivity(Intent(c,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));i.waitForIdleSync();i.runOnMainSync{BackgroundSyncService.stop(c)};Thread.sleep(600)
   i.runOnMainSync{Bridge.save(c,uri);BackgroundSyncService.start(c)};waitFor("initial channels authenticated"){connected()};device.pressHome()
   val id=RememberedComputers.active.value;rpc("stop");waitFor("desktop exit detected"){!CompanionLink.state.value.connected&&!Bridge.state.value.verified};Thread.sleep(18000);rpc("start");waitFor("desktop boots while phone stays on home screen"){connected()};assertEquals(id,RememberedComputers.active.value)
   rpc("recover");waitFor("desktop resume/network recovery"){connected()&&rpc("state").optBoolean("companion")}
   device.executeShellCommand("svc wifi disable");waitFor("wifi loss stops channels"){!CompanionLink.state.value.connected&&!Bridge.state.value.verified};device.executeShellCommand("svc wifi enable");waitFor("wifi returns without reopening activity"){connected()}
   repeat(2){device.executeShellCommand("svc wifi disable");Thread.sleep(800);device.executeShellCommand("svc wifi enable");Thread.sleep(1000)};waitFor("rapid wifi changes leave one working generation"){connected()};Thread.sleep(2000);assertTrue(connected())
   device.sleep();rpc("recover");Thread.sleep(1000);waitFor("screen off restores all channels"){connected()&&rpc("state").optBoolean("online")};assertFalse(device.isScreenOn);device.wakeUp();device.executeShellCommand("wm dismiss-keyguard")
   device.executeShellCommand("svc wifi disable");waitFor("offline before service restart"){!Bridge.state.value.verified};i.runOnMainSync{BackgroundSyncService.stop(c)};waitFor("old service stopped"){!BackgroundSyncService.running.value};c.startActivity(Intent(c,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));i.waitForIdleSync();i.runOnMainSync{BackgroundSyncService.start(c)};waitFor("service started without wifi"){BackgroundSyncService.running.value};device.pressHome();device.executeShellCommand("svc wifi enable");waitFor("wifi arrives after background service started"){connected()}
   i.runOnMainSync{BackgroundSyncService.stop(c)};waitFor("explicit stop respected"){!BackgroundSyncService.running.value};rpc("recover");Thread.sleep(2500);assertFalse(CompanionLink.state.value.connected);assertFalse(BackgroundSyncService.wanted(c));File(c.getExternalFilesDir(null),"reconnect-results.txt").appendText("PASS user stop does not auto-reenable\n")
  }finally{device.executeShellCommand("svc wifi enable");runCatching{rpc("start")};i.runOnMainSync{BackgroundSyncService.stop(c)}}
 }
 @Test fun repeatedScreenOffRecovery(){val uri=File(c.getExternalFilesDir(null),"reconnect-pair.txt").readText();val device=UiDevice.getInstance(i)
  try{rpc("start");rpc("restore");device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");c.startActivity(Intent(c,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));i.waitForIdleSync();i.runOnMainSync{BackgroundSyncService.stop(c)};Thread.sleep(600);i.runOnMainSync{Bridge.save(c,uri);BackgroundSyncService.start(c)};waitFor("stress initial"){connected()};device.pressHome();device.sleep();repeat(8){rpc("recover");Thread.sleep(200);waitFor("screen off recovery cycle $it"){connected()&&rpc("state").optBoolean("companion")&&rpc("state").optBoolean("online")};Thread.sleep(500)}
  }finally{device.wakeUp();i.runOnMainSync{BackgroundSyncService.stop(c)}}
 }
 @Test fun silentRouterDropExpiresAndRecovers(){val uri=File(c.getExternalFilesDir(null),"reconnect-pair.txt").readText();val device=UiDevice.getInstance(i)
  try{rpc("start");rpc("restore");device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");c.startActivity(Intent(c,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));i.waitForIdleSync();i.runOnMainSync{BackgroundSyncService.stop(c)};Thread.sleep(500);i.runOnMainSync{Bridge.save(c,uri.replace("port=32649","port=32669"));BackgroundSyncService.start(c)};waitFor("proxy channels connected"){connected()};device.pressHome();rpc("blackhole");waitFor("silent loss detected without wifi event",50000){!Bridge.state.value.verified&&!CompanionLink.state.value.connected};rpc("restore");waitFor("silent route restored without opening activity",35000){connected()}
  }finally{runCatching{rpc("restore")};i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,uri)};Thread.sleep(500)}
 }
 @Test fun reachableRememberedComputerDoesNotReplaceSelectedPeer(){val uri=File(c.getExternalFilesDir(null),"reconnect-pair.txt").readText();val original=PairConfig.parse(uri);val device=UiDevice.getInstance(i)
  try{rpc("start");device.wakeUp();device.executeShellCommand("wm dismiss-keyguard");c.startActivity(Intent(c,MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));i.waitForIdleSync();i.runOnMainSync{BackgroundSyncService.stop(c)};Thread.sleep(500);i.runOnMainSync{Bridge.save(c,uri);Bridge.save(c,uri.replace(original.token,"EF".repeat(32)));BackgroundSyncService.start(c)};device.pressHome();val selected=RememberedComputers.active.value
   waitFor("other remembered peer available"){DevicePresence.online.value[transferPeer(original)]==true};Thread.sleep(2000);assertEquals(selected,RememberedComputers.active.value);assertFalse(Bridge.state.value.verified);assertFalse(CompanionLink.state.value.connected)
  }finally{i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,uri)};Thread.sleep(500)}
 }
 @Test fun wifiSnapshotRequiresUsableAddress(){assertNull(PeerNetworkMonitor.fingerprint(LinkProperties()));val manager=c.getSystemService(android.net.ConnectivityManager::class.java);val network=PeerNetworkMonitor.wifi(c);assertNotNull(network);val properties=manager.getLinkProperties(network!!);assertNotNull(PeerNetworkMonitor.fingerprint(properties));assertEquals(PeerNetworkMonitor.fingerprint(properties),PeerNetworkMonitor.fingerprint(manager.getLinkProperties(network)))}
 @Test fun staleAddressRediscoveryKeepsCertificateAndPeer(){rpc("start");val uri=File(c.getExternalFilesDir(null),"reconnect-pair.txt").readText();val saved=PairConfig.parse(uri);try{i.runOnMainSync{BackgroundSyncService.stop(c);Bridge.save(c,uri.replace("host=10.0.2.2","host=10.0.2.99"))};val(found,tls)=PeerConnector.open(c,2500){ctx,pair->PeerConnector.discover(ctx,pair,setOf("10.0.2.2"),32650)};tls.close();assertEquals(saved.pin,found.pin);assertEquals(saved.token,found.token);assertEquals("10.0.2.2",Bridge.config(c).host)}finally{i.runOnMainSync{Bridge.save(c,uri);BackgroundSyncService.stop(c)}}}
}
