package dev.mori
import android.app.*
import android.content.*
import android.content.pm.ServiceInfo
import android.graphics.Rect
import android.hardware.display.*
import android.media.*
import android.media.projection.*
import android.os.*
import android.view.*
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import javax.net.ssl.SSLSocket

data class MirrorStatus(val active:Boolean=false,val message:String="尚未投屏",val frames:Int=0,val suspended:Boolean=false,val needsConsent:Boolean=false)
private data class CaptureSize(val width:Int,val height:Int)
private data class InputGeometry(val source:CaptureSize,val output:CaptureSize,val generation:Int,val epoch:Long)
private data class VideoPlan(val codec:String,val width:Int,val height:Int,val fps:Int,val bitrate:Int,val hardware:Boolean)
class MirrorService:Service(){
 companion object {@Volatile internal var current:MirrorService?=null;private set;val state=MutableStateFlow(MirrorStatus());fun stop(c:Context){c.stopService(Intent(c,MirrorService::class.java))}}
 internal val audioCapturing get()=audio?.isCapturing==true
 private var audio:MirrorAudio?=null
 private val inputReplies=java.util.concurrent.ConcurrentLinkedQueue<String>();@Volatile private var inputProbe=0L
 @Volatile private var sendQueue:VideoSendQueue?=null
 private val encoderGuard=VideoTimings();private val senderGuard=VideoTimings();private val dequeueTimes=VideoTimings();private val codecCommandTimes=VideoTimings();private val copyTimes=VideoTimings();private val maintenanceTimes=VideoTimings();@Volatile private var encoderPriorityRaised=0
 private val cadence=VideoCadence();private val encodeAges=VideoTimings();private val sendTimes=VideoTimings();@Volatile private var sentVideoFrames=0;@Volatile private var actualEncoderLatency=-1;@Volatile private var activeBitrate=24000000
 @Volatile private var projection:MediaProjection?=null;private var display:VirtualDisplay?=null
 private val screen=MirrorScreenPolicy();internal val resumeSession=java.util.UUID.randomUUID().toString()
 @Volatile private var consent: MirrorConsent? = null
 internal fun resumeIntent(): Intent? {
  val owner = consent?.takeIf { it.current(this) } ?: return null
  return owner.attach(Intent(this,CompanionActivity::class.java))
    .putExtra("mirror",true).putExtra("quick",true).putExtra("resumeSession",resumeSession)
 }
 private fun restrictConsent(target: MirrorConsent) =
   target.restrict(ComputerAccess.allowed(this,ComputerAccess.CONTROL,target.peer) && MoriAccessibilityService.current!=null)
 private fun controlAvailable():Boolean {
  val owner = consent ?: return false
  return owner.control && valid() && owner.permitsInput(
    ComputerAccess.allowed(this,ComputerAccess.CONTROL,peer),
    MoriAccessibilityService.current!=null, fullDisplay, !paused && captureReady())
 }
 @Volatile private var screenOff=false;@Volatile private var audioEnabled=false
 @Volatile private var suspendSupported:Boolean?=null
 private val main=Handler(Looper.getMainLooper());private val size=AtomicReference(CaptureSize(1080,2400))
 @Volatile private var running=false;@Volatile private var connection:SSLSocket?=null;@Volatile private var mode="auto";@Volatile private var paused=false;@Volatile private var generation=0
 private val needKey=AtomicBoolean();private val suggestedBitrate=AtomicInteger();@Volatile private var captureRate=120;@Volatile private var geometry:InputGeometry?=null;private var capturedSize:CaptureSize?=null;private var peer="";private var finalReason="投屏已结束";@Volatile private var fullDisplay=Build.VERSION.SDK_INT<34
 private val receiver=object:BroadcastReceiver(){override fun onReceive(c:Context,i:Intent){
  when(i.action){Intent.ACTION_SCREEN_OFF->screenOff=true;Intent.ACTION_SCREEN_ON->screenOff=false}
  syncScreen()
 }}
 override fun onCreate(){super.onCreate();ForegroundConnection.acquire(this,"mirror-service");current=this;val filter=IntentFilter().apply{addAction(Intent.ACTION_SCREEN_OFF);addAction(Intent.ACTION_SCREEN_ON);addAction(Intent.ACTION_USER_PRESENT)};if(Build.VERSION.SDK_INT>=33)registerReceiver(receiver,filter,Context.RECEIVER_NOT_EXPORTED)else @Suppress("DEPRECATION") registerReceiver(receiver,filter)}
 override fun onStartCommand(intent:Intent?,flags:Int,startId:Int):Int{
  if(intent?.action=="stop"){stopSelf();return START_NOT_STICKY}
  @Suppress("DEPRECATION") val grant=intent?.getParcelableExtra<Intent>("grant")
  val requested = intent?.let { MirrorConsent.read(it) }
  if(intent?.action=="resume_capture"){
   if(running && grant!=null && intent.getStringExtra("resumeSession")==resumeSession &&
       requested!=null && requested.current(this) && requested.peer==peer &&
       valid() && screenAvailable() && screen.state().needsConsent){
    try{
     consent = consent?.let { restrictConsent(it.restrict(requested.control)) }
     installProjection(grant)
     syncScreen(true)
    }catch(_:Exception){publishScreen(screen.state())}
   }else if(!running)stopSelf()
   return START_NOT_STICKY
  }
  if(running)return START_NOT_STICKY
  if(grant==null || requested==null || !requested.current(this) ||
      getSystemService(KeyguardManager::class.java).isDeviceLocked){
   stopSelf()
   return START_NOT_STICKY
  }
  try{
   consent=restrictConsent(requested)
   peer=requested.peer
   val manager=getSystemService(NotificationManager::class.java)
   manager.createNotificationChannel(NotificationChannel("screen_share","手机投屏",NotificationManager.IMPORTANCE_LOW))
   startForeground(420,notification(false,false),ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
   running=true;installProjection(grant)
   val bounds=if(Build.VERSION.SDK_INT>=30)getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds else Rect(0,0,resources.displayMetrics.widthPixels,resources.displayMetrics.heightPixels);size.set(CaptureSize(bounds.width(),bounds.height()));if(consent?.control==true)MoriAccessibilityService.current?.resetInputLease() else MoriAccessibilityService.current?.revokeInputLease();state.value=MirrorStatus(true,"正在准备高清投屏");syncScreen(true);Thread({stream()},"Mori.VideoSession").start()
  }catch(_:Exception){state.value=MirrorStatus(false,"未能开始投屏，请重新授权");stopSelf()};return START_NOT_STICKY
 }
 private fun notification(suspended:Boolean,needsConsent:Boolean):Notification{
  val stop=PendingIntent.getService(this,420,Intent(this,MirrorService::class.java).setAction("stop"),PendingIntent.FLAG_IMMUTABLE)
  val openIntent = if(needsConsent) resumeIntent() else null
  val open = PendingIntent.getActivity(this,421,openIntent ?: Intent(this,MainActivity::class.java),
     PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  val name = RememberedComputers.rows.value.firstOrNull { it.id == peer }?.name ?: "当前电脑"
  val title=if(suspended)"投屏已暂停" else "正在向「$name」共享屏幕"
  val text = when {
   needsConsent -> "解锁后点按恢复投屏，在系统弹窗中确认共享"
   suspended -> "手机解锁后自动恢复画面"
   consent?.control==true -> "已允许此电脑使用键鼠"
   else -> "未授权电脑控制"
  }
  val builder=Notification.Builder(this,"screen_share").setSmallIcon(NotificationBrand.small(this)).setContentTitle(title).setContentText(text).setContentIntent(open).setOngoing(true).setOnlyAlertOnce(true).setVisibility(Notification.VISIBILITY_PRIVATE)
  if(needsConsent)builder.addAction(Notification.Action.Builder(null,"恢复投屏",open).build())
  return builder.addAction(Notification.Action.Builder(null,"结束投屏",stop).build()).build()
 }
 private fun screenAvailable()=!screenOff&&getSystemService(PowerManager::class.java).isInteractive&&!getSystemService(KeyguardManager::class.java).isKeyguardLocked
 private fun syncScreen(force:Boolean=false){
  var changed=false
  val value=synchronized(screen){changed=screen.deviceAvailable(screenAvailable());val next=screen.state();if((changed||force)&&next.suspended){if(suspendSupported==true)sendQueue?.suspendCapture(if(next.needsConsent)2 else 1);audio?.paused=true};next}
  if(value.suspended&&suspendSupported==false&&running){finalReason="电脑版本不支持息屏保持，请更新电脑后重试";main.post{if(running)stopSelf()};return}
  if(changed||force)publishScreen(value)
 }
 private fun publishScreen(value:MirrorScreenPolicy.State){main.post{
  if(!running||current!==this||screen.state().epoch!=value.epoch)return@post
  if(value.suspended){MoriAccessibilityService.current?.cancelPointer();MoriAccessibilityService.current?.revokeInputLease();inputReplies.clear()}
  state.value=state.value.copy(active=true,suspended=value.suspended,needsConsent=value.needsConsent,message=when{value.needsConsent->"共享授权已结束，点投屏通知恢复";value.suspended->"手机已息屏，解锁后自动恢复投屏";else->"正在恢复手机画面"})
  getSystemService(NotificationManager::class.java).notify(420,notification(value.suspended,value.needsConsent))
 }}
 private fun installProjection(grant:Intent){
  val owner=getSystemService(MediaProjectionManager::class.java).getMediaProjection(Activity.RESULT_OK,grant)?:throw IllegalStateException("projection_grant")
  owner.registerCallback(object:MediaProjection.Callback(){
   override fun onStop(){
    if(!running||projection!==owner)return
    val retain=screen.state().suspended||!screenAvailable();projection=null
    if(retain&&suspendSupported!=false){val value=synchronized(screen){screen.revoke();val next=screen.state();if(suspendSupported==true)sendQueue?.suspendCapture(2);audio?.paused=true;next};publishScreen(value)}
    else{finalReason="系统已结束投屏";stopSelf()}
   }
   override fun onCapturedContentResize(width:Int,height:Int){if(projection===owner&&width>0&&height>0){capturedSize=CaptureSize(width,height);refreshGeometry();main.postDelayed({if(running&&projection===owner)refreshGeometry()},80)}}
  },main)
  projection=owner;capturedSize=null;fullDisplay=Build.VERSION.SDK_INT<34;synchronized(screen){screen.grant()}
 }
 override fun onConfigurationChanged(config:android.content.res.Configuration){super.onConfigurationChanged(config);if(running){refreshGeometry();main.postDelayed({if(running)refreshGeometry()},80)}}
 private fun refreshGeometry(){val physical=physicalSize();if(physical!=size.get()){MoriAccessibilityService.current?.cancelPointer();size.set(physical)};capturedSize?.let{fullDisplay=kotlin.math.abs(it.width.toDouble()/it.height-physical.width.toDouble()/physical.height)<.04}}
 private fun physicalSize():CaptureSize{val bounds=if(Build.VERSION.SDK_INT>=30)getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds else Rect(0,0,resources.displayMetrics.widthPixels,resources.displayMetrics.heightPixels);return CaptureSize(bounds.width(),bounds.height())}
 private fun valid(timing:VideoTimings?=null):Boolean{val start=if(timing!=null)System.nanoTime()else 0L;try{return running && current===this && consent?.current(this)==true}finally{timing?.add((System.nanoTime()-start)/1000000)}}
 private fun captureReady()=!screen.state().suspended&&screenAvailable()
 private fun plan(input:CaptureSize,quality:String):VideoPlan{
  val profile=when(quality){"detail"->1;"smooth"->2;"compat"->3;else->0}
  val codecs=MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter{it.isEncoder&&it.supportedTypes.any{type->type.equals("video/avc",true)}}.sortedBy{if(it.isHardwareAccelerated)0 else 1}
  for(info in codecs) {
   try {
    val caps=info.getCapabilitiesForType("video/avc")
    if(!caps.colorFormats.contains(MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface))continue
    val video=caps.videoCapabilities?:continue
    var index=0
    while(true){
     val size=MoriMirror.candidate(profile,index++,input.width,input.height,video.widthAlignment,video.heightAlignment)
     if(size==0L)break
     val w=(size ushr 32).toInt();val h=size.toInt()
     if(!video.isSizeSupported(w,h))continue
     val bitrate=video.bitrateRange
     val rate=MoriMirror.rate(profile,w,h,captureRate,video.getSupportedFrameRatesFor(w,h).upper,bitrate.lower,bitrate.upper)
     if(rate==0L)continue
     return VideoPlan(info.name,w,h,(rate ushr 32).toInt(),rate.toInt(),info.isHardwareAccelerated)
    }
   }catch(_:Exception){}
  }
  throw IllegalStateException("No surface encoder")
 }
 internal fun pointerAllowed(g:Int) = controlAvailable() &&
   geometry?.let { screen.accepts(it.epoch) && it.generation==g && it.source==size.get() }==true
 private fun executeInput(command:JSONObject,expectedConnection:SSLSocket?=connection,attempt:Int=0){
  if(connection!==expectedConnection || !pointerAllowed(command.optInt("generation",-1)))return
  val g=geometry?:return
  val kind = command.optString("kind")
  if (kind=="gesture" && MoriAccessibilityService.current?.pointerIdle()==false) {
   if (attempt<8) main.postDelayed({executeInput(command,expectedConnection,attempt+1)},16)
   return
  }
  val data=JSONObject(command.toString())
  if (kind=="pointer" && data.optString("phase")=="cancel") {
   MoriAccessibilityService.current?.execute(data)
   return
  }
  fun remap(xName:String, yName:String):Boolean {
   val x=MoriMirror.mapAxis(data.optDouble(xName,Double.NaN),g.source.width,g.source.height,g.output.width,g.output.height)
   val y=MoriMirror.mapAxis(data.optDouble(yName,Double.NaN),g.source.height,g.source.width,g.output.height,g.output.width)
   if (!x.isFinite() || !y.isFinite()) return false
   data.put(xName,x);data.put(yName,y)
   return true
  }
  if ((kind=="pointer" || kind=="gesture") && !remap("x","y")) return
  if (kind=="gesture" && !remap("endX","endY")) return
  MoriAccessibilityService.current?.execute(data)
 }
 private fun packet(kind:Int,time:Long,data:ByteArray=byteArrayOf(),replace:Boolean=false,captureEpoch:Long?=null):Boolean=synchronized(screen){require(data.size<=8*1024*1024);if(kind in 1..6&&(captureEpoch==null||!screen.accepts(captureEpoch)||!screenAvailable()))return@synchronized false;if(sendQueue?.offer(VideoWirePacket(kind,time.coerceAtLeast(0),data),replace)!=true)throw java.io.IOException("video_closed");true}

 private fun publishFrame(queue:VideoSendQueue,frame:VideoWirePacket,captureEpoch:Long):Boolean {
  var handedOff=false
  try{
   synchronized(screen){
    if(sendQueue!==queue||!screen.accepts(captureEpoch)||!screenAvailable())return false
    handedOff=true
    if(!queue.offer(frame))throw java.io.IOException("video_closed")
   }
   return true
  }finally{if(!handedOff)queue.release(frame)}
 }

 private fun stream(){var encoder:MediaCodec?=null;var surface:Surface?=null;var controls:Thread?=null;var sender:Thread?=null;var pointerInbox:PointerInbox?=null;var outputWorker:VideoOutputWorker?=null
  try{val(pair,tls)=PeerConnector.open(this,20000);connection=tls;tls.sendBufferSize=65536;tls.tcpNoDelay=true;val sentAt=System.currentTimeMillis();Transport.write(tls,Transport.request(pair,"screen_stream_v2"));val incoming=MoriFrames(tls.inputStream);val hello=incoming.next();Transport.requireOk(hello);if(hello.optString("reason")!="video_ready")throw IllegalStateException();if(transferPeer(pair)!=peer||!valid())return;val keyboardWire=hello.optBoolean("keyboard",false);mode=hello.optString("mode","auto");val clockOffset=VideoClock.offset(sentAt,System.currentTimeMillis(),hello.optLong("serverReceivedAt"),hello.optLong("serverTime"));val clockBase=System.currentTimeMillis()-System.nanoTime()/1000000+clockOffset
   suspendSupported=hello.optBoolean("screenSuspend",false);val audioSession=hello.optString("audioSession");audioEnabled=hello.optBoolean("audioEnabled",false)
   val queue=VideoSendQueue({needKey.set(true)});sendQueue=queue;val telemetry=hello.optBoolean("pipelineTelemetry",false)
   syncScreen(true)
   sender=Thread({
    try{
     val output=VideoPacketWriter(tls.outputStream)
     while(running&&connection===tls){
      val packet=queue.take()?:break
      try{
       if(!valid(senderGuard)||connection!==tls)break
       if(queue.shouldResync(packet)){queue.resync();continue}
       val before=System.nanoTime()
       output.write(packet)
       if(packet.frame){sendTimes.add((System.nanoTime()-before)/1000000);sentVideoFrames++}
      }finally{queue.release(packet)}
     }
    }catch(_:Exception){if(connection===tls){running=false;runCatching{tls.close()};main.post{stopSelf()}}}
   },"Mori.VideoSender").apply{start()}
   val resumeOutput=AtomicBoolean();val resumeRequest=AtomicLong()
   val inputInbox=PointerInbox({work->main.post{work()}},{cmd->if(connection===tls)executeInput(cmd)});pointerInbox=inputInbox
   val rateControl=VideoRateControl()
   controls=Thread({try{var lastResume=0L;while(valid()&&connection===tls){val cmd=incoming.next();when(cmd.optString("kind")){
    "quality"->{val next=cmd.optString("mode");if(next in listOf("auto","detail","smooth","compat"))mode=next}
    "audio"->{audioEnabled=cmd.optBoolean("enabled",false);audio?.enabled=audioEnabled}
    "pause"->{paused=cmd.optBoolean("paused");audio?.paused=paused||!captureReady();val resume=cmd.optLong("resume",0);if(!paused&&resume>lastResume){resumeRequest.set(resume);resumeOutput.set(true);lastResume=resume};if(paused)main.post{MoriAccessibilityService.current?.cancelPointer()}}
    "keyframe"->needKey.set(true)
    "video_feedback"->if(mode=="auto"){
     val next=rateControl.feedback(cmd.optInt("latencyMs"),cmd.optDouble("fps"))
     if(next>0)suggestedBitrate.set(next)
    }
    "input_probe"->{if(!keyboardWire || !controlAvailable())continue;val probe=cmd.optLong("probe");val started=SystemClock.elapsedRealtime();main.post(object:Runnable{override fun run(){if(connection!==tls||!controlAvailable())return;if(MoriAccessibilityService.current?.pointerIdle()==false&&SystemClock.elapsedRealtime()-started<400){main.postDelayed(this,16);return};MoriAccessibilityService.current?.refreshInput();inputProbe=probe}})}
    "input_edit"->{if(!keyboardWire)continue;main.post{if(connection===tls){val request=cmd.optString("request");val reason=if(kotlin.math.abs(System.currentTimeMillis()+clockOffset-cmd.optLong("sentAt",0))>1500)"expired"else if(!pointerAllowed(cmd.optInt("generation",-1)))"not_available"else MoriAccessibilityService.current?.applyInput(cmd)?:"unavailable";if(inputReplies.size<32)inputReplies.offer(JSONObject().put("type","input_result").put("request",request.take(64)).put("reason",reason).toString())}}}
    "gesture","pointer","action","text"->{if(pointerAllowed(cmd.optInt("generation",-1)))inputInbox.offer(cmd)}
   }}}catch(_:Exception){}finally{if(connection===tls){running=false;runCatching{tls.close()};main.post{stopSelf()}}}},"Mori.VideoControl").apply{start()}
   var lastTelemetry=0L;var nominalBitrate=24000000;val backlog=EncoderBacklogRecovery();var encoderRecoveries=0;val restartOutput=AtomicBoolean();val count=AtomicInteger();val lastPacket=AtomicLong(SystemClock.elapsedRealtime())
   var configuredSize:CaptureSize?=null;var configuredMode="";var configuredEpoch=-1L;var configuredProjection:MediaProjection?=null;var audioProjection:MediaProjection?=null;var pausedApplied=false;var lastControl=false;var lastInput=""
   while(valid(encoderGuard)){
    syncScreen();val capture=screen.state()
    if(capture.suspended){
     runCatching{display?.surface=null}
     if(outputWorker?.stop()==false)throw java.io.IOException("codec_output_stop_timeout")
     outputWorker=null;runCatching{encoder?.stop()};runCatching{encoder?.release()};encoder=null;runCatching{surface?.release()};surface=null;geometry=null;configuredSize=null;backlog.resetStreak();lastControl=false;lastInput=""
     audio?.paused=true
     if(capture.needsConsent){runCatching{display?.release()};display=null;audio?.stop();audio=null;audioProjection=null}
     if(SystemClock.elapsedRealtime()-lastPacket.get()>2000){packet(0,0,replace=true);lastPacket.set(SystemClock.elapsedRealtime())}
     Thread.sleep(60);continue
    }
    try{
    val owner=projection?:continue
    if(configuredEpoch==capture.epoch)outputWorker?.failure?.let{throw it}
    if(restartOutput.getAndSet(false)){configuredSize=null;encoderRecoveries++}
    if(resumeOutput.getAndSet(false))configuredSize=null
    val input=size.get();val requestedMode=mode;if(configuredSize!=input||configuredMode!=requestedMode||configuredEpoch!=capture.epoch){val captureEpoch=capture.epoch;val appliedResume=resumeRequest.get();runCatching{display?.surface=null};if(outputWorker?.stop()==false)throw java.io.IOException("codec_output_stop_timeout");outputWorker=null;restartOutput.set(false);runCatching{encoder?.stop()};encoder?.release();encoder=null;surface?.release();surface=null;if(configuredProjection!==owner){runCatching{display?.release()};display=null;configuredProjection=owner};val p=plan(input,requestedMode);
     if(audioProjection!==owner){audio?.stop();audio=null;if(audioSession.length==32)audio=MirrorAudio(this,owner,audioSession,peer,clockBase).apply{enabled=audioEnabled;this.paused=paused||!captureReady();start()};audioProjection=owner}
     audio?.paused=paused||!captureReady()
     val codec=MediaCodec.createByCodecName(p.codec);encoder=codec
     val format=MediaFormat.createVideoFormat("video/avc",p.width,p.height).apply{setInteger(MediaFormat.KEY_COLOR_FORMAT,MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);setInteger(MediaFormat.KEY_BIT_RATE,p.bitrate);setInteger(MediaFormat.KEY_FRAME_RATE,p.fps);setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER,p.fps.toFloat());setInteger(MediaFormat.KEY_I_FRAME_INTERVAL,1);setInteger(MediaFormat.KEY_MAX_B_FRAMES,0);setInteger(MediaFormat.KEY_LATENCY,1);setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER,1000000);setInteger(MediaFormat.KEY_COLOR_STANDARD,MediaFormat.COLOR_STANDARD_BT709);setInteger(MediaFormat.KEY_COLOR_RANGE,MediaFormat.COLOR_RANGE_LIMITED);setInteger(MediaFormat.KEY_COLOR_TRANSFER,MediaFormat.COLOR_TRANSFER_SDR_VIDEO);setInteger(MediaFormat.KEY_PRIORITY,0);setFloat(MediaFormat.KEY_OPERATING_RATE,p.fps.toFloat())}
     if(codec.codecInfo.getCapabilitiesForType("video/avc").profileLevels.any{it.profile==MediaCodecInfo.CodecProfileLevel.AVCProfileHigh})format.setInteger(MediaFormat.KEY_PROFILE,MediaCodecInfo.CodecProfileLevel.AVCProfileHigh);try{codec.configure(format,null,null,MediaCodec.CONFIGURE_FLAG_ENCODE)}catch(e:Exception){codec.reset();format.removeKey(MediaFormat.KEY_OPERATING_RATE);try{codec.configure(format,null,null,MediaCodec.CONFIGURE_FLAG_ENCODE)}catch(_:Exception){codec.reset();format.removeKey(MediaFormat.KEY_LATENCY);codec.configure(format,null,null,MediaCodec.CONFIGURE_FLAG_ENCODE)}};activeBitrate=p.bitrate;nominalBitrate=p.bitrate;surface=codec.createInputSurface();cadence.reset();encodeAges.clear();codec.start();generation++;main.post{MoriAccessibilityService.current?.cancelPointer()};geometry=InputGeometry(input,CaptureSize(p.width,p.height),generation,captureEpoch);configuredSize=input;configuredMode=requestedMode;configuredEpoch=captureEpoch;suggestedBitrate.set(0);pausedApplied=paused
     if(display==null)display=owner.createVirtualDisplay("Mori HD",p.width,p.height,resources.displayMetrics.densityDpi,DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR,if(paused)null else surface,null,main)else{display!!.resize(p.width,p.height,resources.displayMetrics.densityDpi);display!!.surface=if(paused)null else surface}
     captureRate=(display!!.display.refreshRate+0.5f).toInt().coerceIn(1,120);val effectiveFps=minOf(p.fps,captureRate);val canControl=controlAvailable();lastControl=canControl;val meta=JSONObject().put("width",p.width).put("height",p.height).put("fps",effectiveFps).put("bitrate",p.bitrate).put("hardware",p.hardware).put("encoder",p.codec).put("generation",generation).put("clockBase",clockBase).put("control",canControl).put("pointer",true).put("audio",audioSession.length==32).put("keyboard",keyboardWire&&Build.VERSION.SDK_INT>=33).put("appVersion",UpdateManager.version(this)).put("mode",requestedMode).put("freshResume",true).put("resume",appliedResume)
     packet(1,0,meta.toString().toByteArray(),captureEpoch=captureEpoch);val visibleState=MirrorStatus(true,"${p.width} × ${p.height} · 最高 ${effectiveFps} 帧",count.get());main.post{if(running&&current===this&&screen.accepts(captureEpoch))state.value=visibleState}
     // Metadata is queued before this owner can publish codec configuration or frames.
     val outputInfo=MediaCodec.BufferInfo()
     outputWorker=VideoOutputWorker(
      prepare={
       val priority=if(p.hardware)android.os.Process.THREAD_PRIORITY_DISPLAY else android.os.Process.THREAD_PRIORITY_DEFAULT
       runCatching{android.os.Process.setThreadPriority(priority)}
       encoderPriorityRaised=if(p.hardware&&android.os.Process.getThreadPriority(android.os.Process.myTid())<=android.os.Process.THREAD_PRIORITY_DISPLAY)1 else 0
      },
      cleanup={runCatching{codec.stop()};codec.release()},
      read=read@{
       if(!running||connection!==tls||restartOutput.get())return@read false
       val commandAt=System.nanoTime()
       if(needKey.getAndSet(false))runCatching{codec.setParameters(Bundle().apply{putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME,0)})}
       val rate=suggestedBitrate.getAndSet(0)
       if(rate>0)runCatching{codec.setParameters(Bundle().apply{putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE,rate)});activeBitrate=rate}
       codecCommandTimes.add((System.nanoTime()-commandAt)/1000000)
       val dequeueAt=System.nanoTime();val index=codec.dequeueOutputBuffer(outputInfo,10000);dequeueTimes.add((System.nanoTime()-dequeueAt)/1000000)
       if(index==MediaCodec.INFO_OUTPUT_FORMAT_CHANGED){
        val f=codec.outputFormat;actualEncoderLatency=if(f.containsKey(MediaFormat.KEY_LATENCY))f.getInteger(MediaFormat.KEY_LATENCY)else -1
        val config=java.io.ByteArrayOutputStream();for(key in listOf("csd-0","csd-1")){f.getByteBuffer(key)?.duplicate()?.let{buffer->val b=ByteArray(buffer.remaining());buffer.get(b);config.write(b)}}
        if(config.size()>0)packet(2,0,config.toByteArray(),captureEpoch=captureEpoch)
       }else if(index>=0){val copyAt=System.nanoTime();try{
        if(outputInfo.size>0&&outputInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG==0){
         val buffer=codec.getOutputBuffer(index)!!;buffer.position(outputInfo.offset);buffer.limit(outputInfo.offset+outputInfo.size)
          val kind=if(outputInfo.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME!=0)4 else 3
          val frame=queue.copyFrame(kind,outputInfo.presentationTimeUs,buffer,outputInfo.size)
          val outputAt=System.nanoTime()/1000;cadence.frame(outputInfo.presentationTimeUs,outputAt)
         val ageMs=(outputAt-outputInfo.presentationTimeUs)/1000;encodeAges.add(ageMs)
         if(backlog.observe(ageMs,SystemClock.elapsedRealtime(),paused||mode!="auto"))restartOutput.set(true)
          if(publishFrame(queue,frame,captureEpoch)){
          val frames=count.incrementAndGet();lastPacket.set(SystemClock.elapsedRealtime())
          if(frames%30==0)main.post{if(running&&current===this&&screen.accepts(captureEpoch))state.value=state.value.copy(frames=frames)}
         }
        }
       }finally{codec.releaseOutputBuffer(index,false);copyTimes.add((System.nanoTime()-copyAt)/1000000)}}
       true
      }).start()
     encoder=null // Ownership (including stop/release) belongs solely to outputWorker now.
    }
    if(outputWorker==null)break
    if(paused!=pausedApplied){backlog.resetStreak();display?.surface=if(paused)null else surface;pausedApplied=paused;if(!paused)needKey.set(true)}
    val maintenanceAt=System.nanoTime()
    val controlNow=controlAvailable()
    if(controlNow!=lastControl){
     main.post {
      if (current===this) {
       val service=MoriAccessibilityService.current
       service?.cancelPointer()
       if (controlAvailable()) service?.resetInputLease() else service?.revokeInputLease()
      }
     }
     lastControl=controlNow
     packet(5,0,JSONObject().put("control",controlNow).toString().toByteArray(),true,captureEpoch=capture.epoch)
    }
    if(keyboardWire){val inputState=(if (controlNow) MoriAccessibilityService.current?.inputState() else null)?:RemoteInputState(reason="not_available");val inputMessage=JSONObject().put("type","input_state").put("generation",generation).put("probe",inputProbe).put("token",if(inputState.ready)inputState.token else "").put("ready",controlNow&&inputState.ready).put("reason",if(controlNow)inputState.reason else "not_available").toString();if(inputMessage!=lastInput){lastInput=inputMessage;packet(6,0,inputMessage.toByteArray(),captureEpoch=capture.epoch)};repeat(8){inputReplies.poll()?.let{packet(6,0,it.toByteArray(),captureEpoch=capture.epoch)}}}
    maintenanceTimes.add((System.nanoTime()-maintenanceAt)/1000000)
    val tick=SystemClock.elapsedRealtime();if(tick-lastTelemetry>=1000){
     lastTelemetry=tick;val writeMs=sendTimes.p95();val dropped=queue.dropped
     val next=rateControl.evaluate(mode=="auto",writeMs,dropped,activeBitrate,nominalBitrate)
     if(next>0)suggestedBitrate.set(next)
     if(telemetry)packet(7,0,JSONObject().put("encodeAgeP95Ms",encodeAges.p95()).put("sendP95Ms",writeMs).put("droppedBeforeSend",dropped).put("sendQueueHighWater",queue.highWater).put("sentFrames",sentVideoFrames).put("activeBitrate",activeBitrate).put("encoderLatencyFrames",actualEncoderLatency).put("sourceGapP95Ms",cadence.source.p95()).put("outputGapP95Ms",cadence.output.p95()).put("idleGaps",cadence.idleGaps).put("coalescedPointerMoves",inputInbox.coalesced).put("encoderRecoveries",encoderRecoveries).put("outputThreadIsolated",1).put("encoderGuardMaxMs",encoderGuard.max()).put("senderGuardMaxMs",senderGuard.max()).put("dequeueMaxMs",dequeueTimes.max()).put("codecCommandMaxMs",codecCommandTimes.max()).put("copyMaxMs",copyTimes.max()).put("maintenanceMaxMs",maintenanceTimes.max()).put("encoderPriorityRaised",encoderPriorityRaised).toString().toByteArray(),true)
    }
    if(SystemClock.elapsedRealtime()-lastPacket.get()>2000){packet(0,0,replace=true);lastPacket.set(SystemClock.elapsedRealtime())}
    Thread.sleep(20)
    }catch(e:Exception){if(screen.state().suspended||!screenAvailable()){syncScreen(true);Thread.sleep(20)}else throw e}
   }
  }catch(e:Exception){if(running)finalReason=if(e is BridgeFailure)"连接未完成，请确认两端已更新后重试" else if(e is java.io.IOException)"连接已结束，可重新开始投屏" else "暂时无法启动投屏，请重新尝试"}
  finally{running=false;pointerInbox?.close();sendQueue?.close();sendQueue=null;audio?.stop();audio=null;runCatching{connection?.close()};connection=null;runCatching{display?.release()};display=null;outputWorker?.stop();runCatching{encoder?.stop()};runCatching{encoder?.release()};runCatching{surface?.release()};controls?.join(1000);sender?.join(1000);main.post{stopSelf()}}
 }
 override fun onDestroy(){running=false;synchronized(screen){screen.revoke()};sendQueue?.close();audio?.stop();audio=null;MoriAccessibilityService.current?.cancelPointer();MoriAccessibilityService.current?.revokeInputLease();inputReplies.clear();if(current===this)current=null;runCatching{connection?.close()};connection=null;runCatching{projection?.stop()};projection=null;runCatching{unregisterReceiver(receiver)};state.value=state.value.copy(active=false,message=finalReason,suspended=false,needsConsent=false);stopForeground(STOP_FOREGROUND_REMOVE);ForegroundConnection.release("mirror-service");super.onDestroy()}
 override fun onBind(intent:Intent?)=null
}
