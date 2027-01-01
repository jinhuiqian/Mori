package dev.mori
import android.Manifest
import android.app.UiAutomation
import android.content.*
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import androidx.test.uiautomator.*
import org.junit.*
import org.junit.Assert.*
import java.io.File
import java.net.Socket
import org.json.JSONObject

class CompanionDeviceTest {
 @get:Rule val permissions=GrantPermissionRule.grant(Manifest.permission.POST_NOTIFICATIONS,Manifest.permission.RECORD_AUDIO)
 private val instrumentation get()=InstrumentationRegistry.getInstrumentation()
 private val c get()=instrumentation.targetContext
 private val device get()=UiDevice.getInstance(instrumentation)
 private fun waitFor(timeout:Long=18000,condition:()->Boolean){val end=SystemClock.elapsedRealtime()+timeout;while(SystemClock.elapsedRealtime()<end){if(condition())return;Thread.sleep(100)};val ok=condition();if(!ok){println("FAILED_STATE "+status());println("INPUT_FIELD "+device.findObject(By.desc("multi-input"))?.text+" / "+device.findObject(By.desc("search-input"))?.text);capture("audio-regression-failed")};assertTrue(CompanionLink.state.value.toString()+" mirror="+MirrorService.state.value,ok)}
 private fun control(command:String)=Socket("10.0.2.2",32657).use{s->s.soTimeout=5000;s.outputStream.write((command+"\n").toByteArray());s.inputStream.bufferedReader().readLine()}
 private fun status()=JSONObject(control("status"))
 private fun open(){device.executeShellCommand("am start -W -f 0x14000000 -n dev.mori/.MainActivity");c.startActivity(Intent(c,CompanionActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));assertTrue("companion page visible",device.wait(Until.hasObject(By.text("设备互通")),6000))}
 private fun fixture(){c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.CompanionFixtureActivity")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));device.wait(Until.hasObject(By.text("复制")),5000)}
 private fun capture(name:String){Thread.sleep(1200);device.waitForIdle(1500);val dir=File(c.getExternalFilesDir(null),"companion-qa").apply{mkdirs()};device.takeScreenshot(File(dir,name+".png"))}
 @Before fun setup(){Configurator.getInstance().uiAutomationFlags=UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES;instrumentation.getUiAutomation(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);instrumentation.runOnMainSync{CompanionLink.stop();MirrorService.stop(c);Bridge.save(c,File(c.getExternalFilesDir(null),"test-pair.txt").readText());check(ComputerAccess.set(c,ComputerAccess.CLIPBOARD,true));check(CompanionLink.setControl(c,true));BackgroundSyncService.start(c)};open();waitFor{CompanionLink.state.value.connected};val automation=instrumentation.getUiAutomation(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);for(command in listOf("settings put secure enabled_accessibility_services null","settings put secure enabled_accessibility_services dev.mori/dev.mori.MoriAccessibilityService","settings put secure accessibility_enabled 1")){android.os.ParcelFileDescriptor.AutoCloseInputStream(automation.executeShellCommand(command)).use{it.readBytes()};if(command.endsWith("null"))Thread.sleep(350)};waitFor{MoriAccessibilityService.current!=null}}
 @After fun cleanup(){device.wakeUp();if(device.currentPackageName=="dev.mori.test")device.pressBack();instrumentation.runOnMainSync{MirrorService.stop(c);BackgroundSyncService.stop(c)};Thread.sleep(250)}
 private fun beginCapture(){
  device.executeShellCommand("am start -W -f 0x14000000 -n dev.mori/.MainActivity");val start=device.wait(Until.findObject(By.text("投屏")),6000);assertNotNull("home cast button",start);start!!.click();val consent=device.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button1")),5000);if(consent==null)capture("audio-consent-missing");assertNotNull("system projection consent",consent);consent!!.click();waitFor{MirrorService.state.value.active&&status().optBoolean("mirror")}
 }

 @Test fun cancellingConsentNeverStreams(){device.executeShellCommand("am start -W -f 0x14000000 -n dev.mori/.MainActivity");device.wait(Until.findObject(By.text("投屏")),5000).click();val cancel=device.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button2")),5000);assertNotNull(cancel);cancel.click();Thread.sleep(500);assertFalse(MirrorService.state.value.active);assertFalse(status().optBoolean("mirror"));capture("android-consent-cancelled")}
 @Test fun lockStopsProjectionAndDoesNotRestartOnWake(){beginCapture();waitFor{status().optLong("frames")>3};device.sleep();waitFor{!MirrorService.state.value.active&&!status().optBoolean("mirror")};device.wakeUp();device.pressMenu();Thread.sleep(600);assertFalse(MirrorService.state.value.active);open()}
 @Test fun changingPeerStopsProjection(){beginCapture();instrumentation.runOnMainSync{Bridge.forget(c)};waitFor{!MirrorService.state.value.active&&!status().optBoolean("mirror")};assertFalse(Bridge.paired(c))}
 @Test fun failedClipboardCanRetrySameText(){control("fail-next");fixture();val before=CompanionLink.state.value.sent;device.findObject(By.text("复制")).click();waitFor{CompanionLink.state.value.message.contains("请再复制")};assertEquals(before,CompanionLink.state.value.sent);device.findObject(By.text("复制")).click();waitFor{CompanionLink.state.value.sent>before};assertEquals("外部复制验证 · 68152",status().optString("text"))}
 @Test fun largeTextLayout(){val automation=instrumentation.getUiAutomation(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);fun scale(value:String){android.os.ParcelFileDescriptor.AutoCloseInputStream(automation.executeShellCommand("settings put system font_scale $value")).use{it.readBytes()}};try{scale("1.3");Thread.sleep(1000);open();capture("android-large-text");assertTrue(device.hasObject(By.text("跨设备粘贴")))}finally{scale("1.0")}}
 @Test fun externalCopyAndReverseClipboard(){fixture();device.findObject(By.text("复制")).click();waitFor{status().optString("text")=="外部复制验证 · 68152"&&CompanionLink.state.value.sent>0};assertTrue(CompanionLink.state.value.sent>0);assertEquals("dev.mori.test",device.currentPackageName);open();waitFor{CompanionLink.state.value.connected};control("queue");waitFor{CompanionLink.state.value.received>0};instrumentation.runOnMainSync{assertEquals("电脑到手机验证 · 92841",c.getSystemService(ClipboardManager::class.java).primaryClip!!.getItemAt(0).text.toString())};Thread.sleep(7000);capture("android-clipboard-light");val sent=CompanionLink.state.value.sent;Thread.sleep(500);assertEquals(sent,CompanionLink.state.value.sent)}
 @Test fun projectionConsentControlAndStop(){
  device.executeShellCommand("am start -W -f 0x14000000 -n dev.mori/.MainActivity");val start=device.wait(Until.findObject(By.text("投屏")),5000);assertNotNull(start);start.click();Thread.sleep(500);capture("android-screen-consent");val consent=device.wait(Until.findObject(By.pkg("com.android.systemui").res("android:id/button1")),5000);assertNotNull("system projection consent missing",consent);consent.click();waitFor{MirrorService.state.value.active&&status().optLong("frames")>3};fixture();Thread.sleep(700);control("tap");waitFor{device.hasObject(By.text("点击 1"))};device.findObject(By.clazz("android.widget.EditText")).click();Thread.sleep(400);control("text");waitFor{device.hasObject(By.text("电脑输入验证"))};device.pressBack();control("capture");capture("android-control-proof");control("home");waitFor{device.currentPackageName!="dev.mori.test"};control("stopmirror");waitFor{!MirrorService.state.value.active};assertFalse(status().optBoolean("mirror"));open();capture("android-projection-stopped")
 }
 @Test fun optOutRejectsNewCopies(){instrumentation.runOnMainSync{CompanionLink.setEnabled(c,false)};waitFor{CompanionLink.state.value.connected};val before=status().optInt("received");fixture();device.findObject(By.text("复制")).click();Thread.sleep(900);assertEquals(before,status().optInt("received"));assertFalse(CompanionLink.ready(c))}
 @Test fun hardwareVideoQualityAndRotation(){
  fun stage(label:String,condition:()->Boolean){try{waitFor{condition()}}catch(e:AssertionError){throw AssertionError("VIDEO stage="+label+" desktop="+status()+" phone="+MirrorService.state.value,e)}}
  device.setOrientationNatural();device.unfreezeRotation();beginCapture();fixture();stage("first"){status().optInt("nativeFrames")>3};var first=status();assertEquals("native GPU decode",1,first.optInt("gpu"));assertTrue(maxOf(first.optInt("width"),first.optInt("height"))>720);val originalMax=maxOf(first.optInt("width"),first.optInt("height"));val gen=first.optInt("generation");control("video-smooth");stage("smooth"){status().optInt("generation")>gen};first=status();assertTrue(maxOf(first.optInt("width"),first.optInt("height"))<=1920);val next=first.optInt("generation");control("video-detail");stage("detail"){status().optInt("generation")>next};assertTrue("detail restores source resolution",maxOf(status().optInt("width"),status().optInt("height"))>=originalMax);
  try{device.setOrientationLeft();stage("landscape"){status().optInt("width")>status().optInt("height")};device.setOrientationNatural();stage("portrait"){status().optInt("height")>status().optInt("width")}}finally{device.setOrientationNatural();device.unfreezeRotation()};control("capture");control("stopmirror");stage("stop"){!MirrorService.state.value.active}
 }
 @Test fun videoDesktopQa(){val done=File(c.getExternalFilesDir(null),"video-qa-stop");done.delete();beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};control("capture");val until=SystemClock.elapsedRealtime()+240000;while(!done.exists()&&SystemClock.elapsedRealtime()<until){Thread.sleep(250)};control("stopmirror");waitFor{!MirrorService.state.value.active}}

 @Test fun pausedVideoRejectsControlUntilResume(){beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};control("video-pause");Thread.sleep(600);control("home");Thread.sleep(600);assertEquals("dev.mori.test",device.currentPackageName);control("video-resume");Thread.sleep(600);control("home");waitFor{device.currentPackageName!="dev.mori.test"};control("stopmirror");waitFor{!MirrorService.state.value.active}}

 @Test fun independentWindowKeepsControlAndCloseStops(){beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};control("main-settings");Thread.sleep(500);control("tap");waitFor{device.hasObject(By.text("点击 1"))};control("main-hide");Thread.sleep(500);control("tap");waitFor{device.hasObject(By.text("点击 2"))};control("main-show");control("main-home");control("video-close");waitFor{!MirrorService.state.value.active&&!status().optBoolean("mirror")}}

 @Test fun continuousPointerMovesBeforeRelease(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};println("POINTER before down");control("pointer-down");waitFor{device.hasObject(By.text("触控按下"))};println("POINTER saw down");control("pointer-move");waitFor(600){device.hasObject(By.text("触控移动"))};println("POINTER saw move before up");control("pointer-up");waitFor{device.hasObject(By.text("触控抬起"))};control("stopmirror")}
 @Test fun continuousPointerReleasesOnStallAndPause(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};control("pointer-down");waitFor{device.hasObject(By.text("触控按下"))};waitFor(2000){device.hasObject(By.text("触控抬起"))};control("pointer-down");waitFor{device.hasObject(By.text("触控按下"))};control("video-pause");waitFor(1500){device.hasObject(By.text("触控抬起"))};control("video-resume");control("stopmirror")}

 @Test fun sustainedMotionResumesAfterPause(){
  beginCapture();c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.CompanionFixtureActivity")).putExtra("animate",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
  waitFor{status().optInt("nativeFrames")>3}
  var previous=status().optInt("nativeFrames")
  repeat(6){block->val start=SystemClock.elapsedRealtime();Thread.sleep(10000);val now=status();val frames=now.optInt("nativeFrames");println("SUSTAINED block=$block frames=${frames-previous} elapsedMs=${SystemClock.elapsedRealtime()-start}");assertEquals("",now.optString("nativeError"));assertTrue("sustained source makes progress",frames-previous>=80);previous=frames}
  control("video-pause");Thread.sleep(700);val paused=status().optInt("nativeFrames");Thread.sleep(700);assertTrue("paused pipeline drains then rests",status().optInt("nativeFrames")-paused<=3)
  control("video-resume");waitFor{status().optInt("nativeFrames")>paused+15};control("capture");control("stopmirror");waitFor{!MirrorService.state.value.active}
 }
 @Test fun applicationTransitionsKeepVideoAndControlAlive(){
  beginCapture()
  repeat(5){iteration->
   val before=status().optInt("nativeFrames");inputFixture();waitFor(5000){status().optInt("nativeFrames")>before+2};focusEditor("multi-input");control("input-unicode");waitFor{device.hasObject(By.text("你好，Mori🙂"))}
   val frames=status().optInt("nativeFrames");c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.CompanionFixtureActivity")).putExtra("animate",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));waitFor(5000){status().optInt("nativeFrames")>frames+15&&status().optBoolean("pointerInteractive")};assertEquals("",status().optString("nativeError"));println("TRANSITION passed=$iteration")
  }
  control("capture");control("stopmirror");waitFor{!MirrorService.state.value.active}
 }
 @Test fun repeatedProjectionSessionsReleaseOutputThread(){
  fun workers()=Thread.getAllStackTraces().keys.count{it.name=="Mori.CodecOutput"&&it.isAlive}
  repeat(3){beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};assertEquals("one codec output owner",1,workers());control("stopmirror");waitFor{!MirrorService.state.value.active&&workers()==0}}
 }
 @Test fun outsideDesktopReleaseReachesPhoneEdgeAndReleasesFinger(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();fixture();waitFor{status().optBoolean("pointerInteractive")};control("pointer-edge");waitFor{device.hasObject(By.text("触控抬起"))};control("tap");waitFor{device.hasObject(By.text("点击 1"))};control("stopmirror")}
 @Test fun desktopClickReturnsThroughRenderedVideo(){
  Configurator.getInstance().waitForIdleTimeout=0;beginCapture();c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.LatencyFixtureActivity")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));assertTrue(device.wait(Until.hasObject(By.desc("latency-surface")),5000));val samples=org.json.JSONArray()
  repeat(5){i->control("latency-arm");waitFor(5000){JSONObject(control("latency-result")).optBoolean("ready")};control("latency-click");waitFor(5000){JSONObject(control("latency-result")).optDouble("ms",-1.0)>=0};val result=JSONObject(control("latency-result"));val ms=result.getDouble("ms");assertTrue("software control/render path responds",ms<1500);samples.put(result);println("CONTROL_RENDER_MS=$ms");if(i<4)device.findObject(By.desc("latency-surface")).click()}
  File(c.getExternalFilesDir(null),"control-latency.json").writeText(samples.toString());control("stopmirror")
 }
 @Test fun desktopBackWorksAndForwardIsUnbound(){
  fun stage(name:String,condition:()->Boolean){try{waitFor{condition()}}catch(e:AssertionError){throw AssertionError("SIDE stage=$name package=${device.currentPackageName} status=${status()}",e)}}
  beginCapture();fixture();stage("ready"){status().optBoolean("pointerInteractive")}
  c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.LatencyFixtureActivity")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));assertTrue(device.wait(Until.hasObject(By.desc("latency-surface")),5000))
  assertEquals("ignored",control("side-back-inactive"));Thread.sleep(400);assertTrue(device.hasObject(By.desc("latency-surface")))
  assertEquals("back",control("side-back"));println("SIDE back sent");stage("back"){device.hasObject(By.text("点击 0"))}
  for(command in listOf("side-home","side-home-key","side-home-command")){assertEquals("ignored",control(command));Thread.sleep(200);assertTrue(device.hasObject(By.text("点击 0")))}
  control("stopmirror")
 }
 @Test fun videoMotionPerformance(){beginCapture();c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.CompanionFixtureActivity")).putExtra("animate",true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));waitFor{status().optInt("nativeFrames")>3};Thread.sleep(1500);val before=status().optInt("nativeFrames");val measurementStart=SystemClock.elapsedRealtime();Thread.sleep(8000);val elapsed=SystemClock.elapsedRealtime()-measurementStart;val after=status().optInt("nativeFrames");println("MOTION_SAMPLE frames=${after-before} elapsedMs=$elapsed fps=${(after-before)*1000.0/elapsed}");assertTrue("moving fixture displays at least 10fps",after-before>=80);control("capture");control("stopmirror");waitFor{!MirrorService.state.value.active}}

 @Test fun pairingHotPathDoesNotReenterKeyStore(){
  val stored=c.getSharedPreferences("bridge",0).getString("pair",null)!!
  val oldStart=SystemClock.elapsedRealtimeNanos();repeat(30){transferPeer(PairConfig.parse(Bridge.unseal(stored)))};val oldNanos=SystemClock.elapsedRealtimeNanos()-oldStart
  val expected=transferPeer(c);val before=Bridge.pairingDecryptions;var hotNanos=0L
  instrumentation.runOnMainSync{val start=SystemClock.elapsedRealtimeNanos();repeat(3000){assertEquals(expected,transferPeer(c))};hotNanos=SystemClock.elapsedRealtimeNanos()-start}
  assertEquals("warm identity path must not decrypt",before,Bridge.pairingDecryptions)
  val report=JSONObject().put("baselineUncachedLookups",30).put("baselineNsPerLookup",oldNanos/30).put("hotLookups",3000).put("hotNsPerLookup",hotNanos/3000).put("additionalKeystoreDecryptions",Bridge.pairingDecryptions-before)
  File(c.getExternalFilesDir(null),"pair-hotpath.json").writeText(report.toString())
 }

 private fun inputFixture(visualQa:Boolean=false){c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.InputFixtureActivity")).putExtra("visualQa",visualQa).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));device.wait(Until.hasObject(By.desc("multi-input")),5000)}
 private fun focusEditor(name:String){device.findObject(By.desc(name)).click();control("input-probe");waitFor{status().optBoolean("inputReady")}}
 @Test fun directInputUnicodeSelectionDeletePasteAndEnter(){
  Configurator.getInstance().waitForIdleTimeout=0;beginCapture();inputFixture();focusEditor("multi-input");control("input-unicode");waitFor{device.findObject(By.desc("multi-input")).text=="你好，Mori🙂"};control("input-all");control("input-replace");waitFor{device.findObject(By.desc("multi-input")).text=="替换AB🙂"};control("input-backspace");waitFor{device.findObject(By.desc("multi-input")).text=="替换AB"};control("input-left");control("input-middle");waitFor{device.findObject(By.desc("multi-input")).text=="替换A中B"};control("input-all");control("input-paste");waitFor{device.findObject(By.desc("multi-input")).text=="第一行\n第二行"};control("input-newline");waitFor{device.findObject(By.desc("multi-input")).text.endsWith("\n")};focusEditor("search-input");control("input-unicode");waitFor{device.findObject(By.desc("search-input")).text=="你好，Mori🙂"};control("input-enter");waitFor{device.hasObject(By.text("搜索次数 1"))};control("stopmirror")
 }
 @Test fun inputLeaseRejectsOldFieldAndComposition(){
  Configurator.getInstance().waitForIdleTimeout=0;beginCapture();inputFixture();focusEditor("multi-input");control("remember-input");control("compose-start");focusEditor("search-input");val originalSearch=device.findObject(By.desc("search-input")).text;control("stale-input");waitFor{status().optString("inputResult")=="editor_changed"};control("compose-finish");Thread.sleep(300);assertEquals(originalSearch,device.findObject(By.desc("search-input")).text);device.findObject(By.desc("protected-input")).click();control("input-probe");waitFor{!status().optBoolean("inputReady")&&status().optString("inputHint").contains("受保护")};control("stale-input");waitFor{status().optString("inputResult")=="protected_editor"};control("input-unicode");Thread.sleep(200);assertFalse(status().optBoolean("inputReady"));control("stopmirror")
 }

 @Test fun inputExpiresAndPausesWithoutReplay(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();inputFixture();focusEditor("multi-input");val original=device.findObject(By.desc("multi-input")).text;control("expired-input");waitFor{status().optString("inputResult")=="expired"};assertEquals(original,device.findObject(By.desc("multi-input")).text);control("video-pause");Thread.sleep(150);control("raw-input");waitFor{status().optString("inputResult")=="not_available"};assertEquals(original,device.findObject(By.desc("multi-input")).text);control("video-resume");control("stopmirror")}
 @Test fun longPressKeepsOneFingerUntilRelease(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();fixture();waitFor{status().optInt("nativeFrames")>3};control("hold-down");repeat(10){Thread.sleep(90);control("hold-beat")};waitFor{device.hasObject(By.text("长按 1"))};control("hold-up");Thread.sleep(200);assertTrue(device.hasObject(By.text("长按 1")));control("stopmirror")}

 @Test fun wheelMovesListAndPauseCancelsPending(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.ScrollFixtureActivity")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));waitFor{status().optBoolean("pointerInteractive")&&device.hasObject(By.desc("scroll-position"))};Thread.sleep(600);println("WHEEL before="+status());control("wheel-burst");waitFor{device.findObject(By.desc("scroll-position")).text.toInt()>0};control("video-pause");Thread.sleep(1600);val at=device.findObject(By.desc("scroll-position")).text;control("wheel-burst");Thread.sleep(500);assertEquals(at,device.findObject(By.desc("scroll-position")).text);control("video-resume");control("stopmirror")}
 @Test fun inputDesktopQa(){val done=File(c.getExternalFilesDir(null),"input-qa-stop");done.delete();beginCapture();inputFixture(true);waitFor{status().optInt("nativeFrames")>3};control("capture");val until=SystemClock.elapsedRealtime()+360000;while(!done.exists()&&SystemClock.elapsedRealtime()<until){Thread.sleep(250)};control("stopmirror");waitFor{!MirrorService.state.value.active}}

 private fun audioFixture(allowed:Boolean=true){c.startActivity(Intent().setComponent(ComponentName("dev.mori.test","dev.mori.AudioFixtureActivity")).putExtra("allowed",allowed).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK));device.wait(Until.hasObject(By.textContains("应用声音同步测试")),5000)}
 @Test fun playbackAudioMutePauseResumeAndEnd(){
  control("audio-unmute");control("audio-volume-80");beginCapture();audioFixture();waitFor{status().getJSONObject("audio").optLong("signals")>10&&status().getJSONObject("audio").optLong("rendered")>4800};assertEquals(0,status().getJSONObject("audio").optInt("error"));control("audio-mute");waitFor{MirrorService.current?.audioCapturing==false};Thread.sleep(250);val muted=status().getJSONObject("audio").optLong("packets");Thread.sleep(300);assertEquals(muted,status().getJSONObject("audio").optLong("packets"));control("audio-unmute");waitFor{status().getJSONObject("audio").optLong("packets")>muted+5};control("video-pause");waitFor{MirrorService.current?.audioCapturing==false};control("video-resume");waitFor{MirrorService.current?.audioCapturing==true};control("audio-volume-zero");waitFor{MirrorService.current?.audioCapturing==false};control("audio-volume-80");waitFor{MirrorService.current?.audioCapturing==true};control("audio-report");control("stopmirror");waitFor{!MirrorService.state.value.active};assertEquals("ended",status().getJSONObject("audio").optString("state"));open()
 }
 @Test fun audioCaptureRespectsPlayerPolicy(){control("audio-unmute");control("audio-volume-80");beginCapture();audioFixture(false);waitFor{status().getJSONObject("audio").optLong("packets")>120};assertEquals(0,status().getJSONObject("audio").optLong("signals"));control("stopmirror");open()}
 @Test fun audioDesktopQa(){val done=File(c.getExternalFilesDir(null),"audio-qa-stop");done.delete();control("audio-unmute");control("audio-volume-80");beginCapture();audioFixture();waitFor{status().getJSONObject("audio").optLong("signals")>5};val until=SystemClock.elapsedRealtime()+240000;while(!done.exists()&&SystemClock.elapsedRealtime()<until){Thread.sleep(250)};control("audio-report");control("stopmirror");open();capture("android-audio-permission")}

 @Test fun quickConsecutiveClicksDoNotBecomeLongPress(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();fixture();waitFor{status().optBoolean("pointerInteractive")};control("double-tap");waitFor(3000){device.hasObject(By.text("点击 2"))};Thread.sleep(750);assertFalse(device.hasObject(By.text("长按 1")));control("stopmirror")}

 @Test fun cancellingPendingClickNeverReplaysIt(){Configurator.getInstance().waitForIdleTimeout=0;beginCapture();fixture();waitFor{status().optBoolean("pointerInteractive")};val generation=status().optInt("generation");instrumentation.runOnMainSync{val service=MoriAccessibilityService.current!!
 fun event(id:Int,sequence:Int,phase:String)=JSONObject().put("kind","pointer").put("generation",generation).put("pointerId",id).put("sequence",sequence).put("phase",phase).put("x",.5).put("y",.5)
 service.execute(event(9001,1,"down"));service.execute(event(9001,2,"up"));service.execute(event(9002,1,"down"));service.execute(event(9002,2,"cancel"))};waitFor{device.hasObject(By.text("点击 1"))};Thread.sleep(800);assertTrue(device.hasObject(By.text("点击 1")));assertFalse(device.hasObject(By.text("长按 1")));control("stopmirror")}

}
