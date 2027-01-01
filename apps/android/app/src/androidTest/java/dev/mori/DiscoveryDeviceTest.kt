package dev.mori
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import android.os.SystemClock
import java.io.File
@RunWith(AndroidJUnit4::class)
class DiscoveryDeviceTest {
 @Test fun udpFindsTrustedPeerAndUpdatesOnlyItsAddress(){
  val i=InstrumentationRegistry.getInstrumentation();val c=i.targetContext;val uri=i.context.assets.open("discovery-pair.txt").bufferedReader().use{it.readText()};val original=PairConfig.parse(uri)
  try{Bridge.save(c,uri.replace("host=10.0.2.2","host=10.0.2.99"));
   val (pair,tls)=PeerConnector.open(c,2500){ctx,saved->PeerConnector.discover(ctx,saved,setOf("10.0.2.2"),32650)};tls.close()
   assertEquals("10.0.2.2",pair.host);assertEquals(original.pin,Bridge.config(c).pin);assertEquals(original.token,Bridge.config(c).token);assertEquals(32649,Bridge.config(c).port)
   assertFalse(Bridge.updateEndpoint(c,original.copy(token="EF".repeat(32)),original.copy(host="10.0.2.44")));assertEquals("10.0.2.2",Bridge.config(c).host)
   Bridge.save(c,uri.replace("host=10.0.2.2","host=10.0.2.99").replace(original.pin,"00".repeat(32)))
   try{PeerConnector.open(c,2500){ctx,saved->PeerConnector.discover(ctx,saved,setOf("10.0.2.2"),32650)};fail("wrong certificate accepted")}catch(_:BridgeFailure){}
   assertEquals("10.0.2.99",Bridge.config(c).host)
  }finally{Bridge.forget(c)}
 }
 @Test fun retryPreservesOriginalIdAndTimestampThenDelivers(){
  val i=InstrumentationRegistry.getInstrumentation();val c=i.targetContext;val uri=i.context.assets.open("discovery-pair.txt").bufferedReader().use{it.readText()};val attempts=java.util.concurrent.CopyOnWriteArrayList<PendingOtp>();val delivered=java.util.concurrent.atomic.AtomicBoolean(false)
  try{Bridge.save(c,uri);c.getSharedPreferences("background",0).edit().putBoolean("enabled",true).commit()
   ReliableDelivery.sendAttempt={ctx,item,allowed->attempts.add(item);if(attempts.size==1)false else Bridge.sendPending(ctx,item,allowed).also{delivered.set(it)}}
   ReliableDelivery.enqueue(c,"918273","模拟重试");val end=SystemClock.elapsedRealtime()+15000;while(!delivered.get()&&SystemClock.elapsedRealtime()<end)Thread.sleep(100)
   assertTrue(delivered.get());assertTrue(attempts.size>=2);assertEquals(attempts[0].id,attempts[1].id);assertEquals(attempts[0].sentAt,attempts[1].sentAt)
   ReliableDelivery.clear();var called=false;ReliableDelivery.sendAttempt={_,_,_->called=true;true};c.getSharedPreferences("background",0).edit().putBoolean("enabled",false).commit();ReliableDelivery.enqueue(c,"112233","模拟停止");Thread.sleep(300);assertFalse(called)
  }finally{ReliableDelivery.clear();ReliableDelivery.sendAttempt=Bridge::sendPending;Bridge.forget(c);c.getSharedPreferences("background",0).edit().putBoolean("enabled",false).commit()}
 }
 @Test fun searchingAndRestoredConnectionStatesRender(){val i=InstrumentationRegistry.getInstrumentation();val c=i.targetContext
  try{val uri=i.context.assets.open("discovery-pair.txt").bufferedReader().use{it.readText()};Bridge.save(c,uri);assertTrue(Bridge.send(c,ping=true));val intent=android.content.Intent(c,MainActivity::class.java).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK);c.startActivity(intent);i.waitForIdleSync();val device=androidx.test.uiautomator.UiDevice.getInstance(i);assertTrue(device.wait(androidx.test.uiautomator.Until.hasObject(androidx.test.uiautomator.By.text("连接电脑")),5000))
   i.runOnMainSync{Bridge.peerState("正在寻找电脑","正在局域网内查找已配对电脑，不需要重新扫码。")};i.waitForIdleSync();assertTrue(device.wait(androidx.test.uiautomator.Until.hasObject(androidx.test.uiautomator.By.text("正在寻找电脑")),5000));Thread.sleep(250);val folder=File(c.getExternalFilesDir(null),"qa").apply{mkdirs()};i.uiAutomation.takeScreenshot().let{bmp->File(folder,"searching.png").outputStream().use{bmp.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}
   i.runOnMainSync{PeerConnector.connected()};i.waitForIdleSync();assertTrue(device.wait(androidx.test.uiautomator.Until.hasObject(androidx.test.uiautomator.By.text("已连接电脑")),5000));Thread.sleep(250);i.uiAutomation.takeScreenshot().let{bmp->File(folder,"connected.png").outputStream().use{bmp.compress(android.graphics.Bitmap.CompressFormat.PNG,100,it)}}
  }finally{Bridge.forget(c)}
 }
}
