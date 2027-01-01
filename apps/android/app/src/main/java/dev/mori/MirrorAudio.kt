package dev.mori
import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.*
import android.media.projection.MediaProjection
import android.os.SystemClock
import org.json.JSONObject
import javax.net.ssl.SSLSocket

/** Playback capture only: never sets a microphone audio source. */
internal class MirrorAudio(private val context:Context,private val projection:MediaProjection,private val session:String,private val peer:String,private val clockBase:Long){
 @Volatile private var running=true
 @Volatile var enabled=false
 @Volatile var paused=false
 @Volatile private var socket:SSLSocket?=null
 @Volatile private var recorder:AudioRecord?=null
 private val worker=Thread({run()},"Mori.PlaybackAudio")
 internal val isCapturing get()=recorder?.recordingState==AudioRecord.RECORDSTATE_RECORDING
 fun start(){worker.start()}
 fun stop(){running=false;runCatching{socket?.close()};runCatching{recorder?.stop()}}
 private fun valid()=running&&MirrorService.current!=null&&Bridge.paired(context)&&runCatching{transferPeer(context)==peer}.getOrDefault(false)
 private fun packet(out:AudioPacketWriter,kind:Int,time:Long,data:ByteArray){out.write(kind,time,data)}
 private fun run(){while(valid()){
  var record:AudioRecord?=null
  try{val(pair,tls)=PeerConnector.open(context,7000);socket=tls;tls.tcpNoDelay=true;tls.sendBufferSize=16384
   Transport.write(tls,Transport.request(pair,"audio_stream_v1"));Transport.write(tls,JSONObject().put("session",session).put("rate",48000).put("channels",2).put("bits",16).put("clockBase",clockBase));Transport.requireOk(MoriFrames(tls.inputStream).next());val out=AudioPacketWriter(tls.outputStream)
   var previous="";var lastStatus=0L;var readFrames=0L;val timestamp=AudioTimestamp();val buffer=ByteArray(1920)
   while(valid()){
    var status=when{context.checkSelfPermission(Manifest.permission.RECORD_AUDIO)!=PackageManager.PERMISSION_GRANTED->"permission";paused->"paused";!enabled->"muted";else->"capturing"}
    if(status!="capturing"){record?.let{runCatching{it.stop()};it.release()};record=null;recorder=null}
    else if(record==null){try{
     val format=AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(48000).setChannelMask(AudioFormat.CHANNEL_IN_STEREO).build()
     val config=AudioPlaybackCaptureConfiguration.Builder(projection).addMatchingUsage(AudioAttributes.USAGE_MEDIA).addMatchingUsage(AudioAttributes.USAGE_GAME).addMatchingUsage(AudioAttributes.USAGE_UNKNOWN).build()
     record=AudioRecord.Builder().setAudioFormat(format).setBufferSizeInBytes(maxOf(7680,AudioRecord.getMinBufferSize(48000,AudioFormat.CHANNEL_IN_STEREO,AudioFormat.ENCODING_PCM_16BIT)*2)).setAudioPlaybackCaptureConfig(config).build()
     if(record.state!=AudioRecord.STATE_INITIALIZED)throw IllegalStateException();record.startRecording();recorder=record;readFrames=0
    }catch(_:Exception){record?.release();record=null;recorder=null;status="unavailable"}}
    val now=SystemClock.elapsedRealtime();if(status!=previous||now-lastStatus>1000){packet(out,0,0,JSONObject().put("state",status).toString().toByteArray());previous=status;lastStatus=now}
    val active=record;if(status!="capturing"||active==null){Thread.sleep(if(status=="unavailable")1000 else 60);continue}
    val n=active.read(buffer,0,buffer.size,AudioRecord.READ_BLOCKING);if(n<=0||n%4!=0)throw java.io.IOException("audio_read")
    val hardware=active.getTimestamp(timestamp,AudioTimestamp.TIMEBASE_MONOTONIC)==AudioRecord.SUCCESS
    val nanos=if(hardware)timestamp.nanoTime else System.nanoTime()
    val at=MoriMirror.pcmTime(readFrames,timestamp.framePosition,nanos,n,hardware)
    readFrames+=n/4
    if(enabled&&!paused&&valid())out.write(1,at,buffer,n)
   }
  }catch(_:Exception){if(valid())try{Thread.sleep(1000)}catch(_:InterruptedException){}}
  finally{runCatching{record?.stop()};runCatching{record?.release()};recorder=null;runCatching{socket?.close()};socket=null}
 }}
}
