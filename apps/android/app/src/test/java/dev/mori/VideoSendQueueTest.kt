package dev.mori
import java.nio.ByteBuffer
import org.junit.Test
import org.junit.Assert.*
class VideoSendQueueTest{
 private fun p(kind:Int,pts:Long=0,size:Int=8)=VideoWirePacket(kind,pts,ByteArray(size))
 @Test fun clockOffsetExcludesWindowStartupWork(){assertEquals(30L,VideoClock.offset(1000,1220,1040,1240));assertEquals(30L,VideoClock.offset(1000,1020,1040,1040))}
 @Test fun preservesCodecConfigurationAndNormalFrameOrder(){val q=VideoSendQueue({});q.offer(p(1));q.offer(p(2));q.offer(p(4,1));q.offer(p(3,2));assertEquals(listOf(1,2,4,3),List(4){q.take()!!.kind});q.close()}
 @Test fun congestionDropsDependentFramesUntilNewKey(){var requests=0;val q=VideoSendQueue({requests++},2);q.offer(p(1));q.offer(p(2));q.offer(p(4,1));q.offer(p(3,2));q.offer(p(3,3));q.offer(p(3,4));assertEquals(1,requests);assertEquals(4,q.dropped);q.offer(p(4,5));q.offer(p(3,6));assertEquals(listOf(1,2,4,3),List(4){q.take()!!.kind});assertTrue(q.highWater<=2);q.close()}
 @Test fun keyAlreadyInHandCanRecoverImmediately(){val q=VideoSendQueue({},1);q.offer(p(4,1));q.offer(p(4,2));assertEquals(2L,q.take()!!.pts);assertEquals(1,q.dropped);q.close()}
 @Test fun byteBudgetAndExplicitResyncKeepMetadata(){val q=VideoSendQueue({},8,20);q.offer(p(1));q.offer(p(2));q.offer(p(4,1,16));q.offer(p(3,2,16));q.offer(p(5));q.resync();q.offer(p(4,3));assertEquals(listOf(1,2,5,4),List(4){q.take()!!.kind});q.close()}
 @Test fun staleFrameDiscardRequiresNewerPicture(){val q=VideoSendQueue({});q.offer(p(1));assertFalse(q.hasNewerFrame(5));q.offer(p(4,6));assertTrue(q.hasNewerFrame(5));assertFalse(q.hasNewerFrame(6));q.close()}
 @Test fun closeWakesWriterWithoutReplayingQueue(){val q=VideoSendQueue({});q.close();assertNull(q.take());assertFalse(q.offer(p(4)))}
 @Test fun slowTransportNeverBuildsUnboundedFrameQueue(){var requests=0;val q=VideoSendQueue({requests++},3);for(i in 0..299){q.offer(p(if(i%30==0)4 else 3,i.toLong()));if(i%10==0)q.poll()};assertTrue(q.highWater<=3);assertTrue(q.dropped>200);assertTrue(requests>0);q.close()}
 @Test fun shortSixtyFpsBurstPreservesDecodableChainWithoutKeyframeReset(){var requests=0;val q=VideoSendQueue({requests++});q.offer(p(1));q.offer(p(2));q.offer(p(4,1000));for(i in 1..3)q.offer(p(3,1000+i*16667L));assertEquals(0,requests);assertEquals(0,q.dropped);assertEquals(listOf(1,2,4,3,3,3),List(6){q.take()!!.kind});q.close()}
 @Test fun sustainedQueueWaitResyncsEvenBelowFrameCountLimit(){var requests=0;var now=0L;val q=VideoSendQueue({requests++},nowUs={now});q.offer(p(4,1000));q.offer(p(3,34000));now=67000;q.offer(p(3,68000));assertEquals(1,requests);assertNull(q.poll());q.offer(p(3,85000));assertNull(q.poll());q.offer(p(4,100000));assertEquals(100000L,q.take()!!.pts);q.close()}
 @Test fun equalTimestampFloodStillHasHardCountBound(){val q=VideoSendQueue({});repeat(1000){q.offer(p(if(it%10==0)4 else 3,1))};assertTrue(q.highWater<=6);assertTrue(q.dropped>0);q.close()}
 @Test fun encoderRecoveryRequiresSustainedBacklogAndHasCooldown(){val r=EncoderBacklogRecovery();assertFalse(r.observe(400,1000,false));assertFalse(r.observe(400,2000,false));assertTrue(r.observe(400,2500,false));assertFalse(r.observe(400,2600,false));assertFalse(r.observe(400,5000,false));assertTrue(r.observe(400,18000,false))}
 @Test fun normalFramesAndPauseBreakBacklogStreak(){val r=EncoderBacklogRecovery();assertFalse(r.observe(400,1000,false));assertFalse(r.observe(20,2000,false));assertFalse(r.observe(400,3000,false));assertFalse(r.observe(400,4000,true));assertFalse(r.observe(400,5000,false));assertFalse(r.observe(400,6000,false));assertTrue(r.observe(400,6500,false))}
 @Test fun resyncUsesNewestQueuedKeyWithoutWaitingForAnother(){var requests=0;val q=VideoSendQueue({requests++});q.offer(p(1));q.offer(p(2));q.offer(p(4,1000));q.offer(p(3,2000));q.offer(p(5));q.offer(p(4,3000));q.offer(p(3,4000));q.resync();assertEquals(0,requests);assertEquals(listOf(1,2,5,4,3),List(5){q.take()!!.kind});assertEquals(2,q.dropped);q.close()}
 @Test fun overflowWithIncomingKeyDoesNotRequestRedundantKey(){var requests=0;val q=VideoSendQueue({requests++},1);q.offer(p(4,1));q.offer(p(4,2));assertEquals(0,requests);assertEquals(2L,q.take()!!.pts);q.offer(p(3,3));assertEquals(3L,q.take()!!.pts);q.close()}
 @Test fun oldEncoderBurstIsNotMistakenForSlowNetwork(){var requests=0;var now=1000000L;val q=VideoSendQueue({requests++},nowUs={now});q.offer(p(4,1000));q.offer(p(3,101000));q.offer(p(3,201000));q.offer(p(3,301000));val first=q.take()!!;assertFalse(q.shouldResync(first));assertEquals(0,requests);assertEquals(0,q.dropped);now+=66000;assertTrue(q.shouldResync(first));q.close()}
 @Test fun lastAvailablePictureIsNotDroppedJustForItsAge(){var now=0L;val q=VideoSendQueue({},nowUs={now});q.offer(p(4,1));val last=q.take()!!;now=999000;assertFalse(q.shouldResync(last));q.close()}

 @Test fun encodedBuffersReturnOnlyWhenTheWriterOrQueueReleasesThem(){
  val q=VideoSendQueue({},1)
  fun frame(kind:Int,value:Byte)=q.copyFrame(kind,1,ByteBuffer.wrap(byteArrayOf(value)),1)
  val first=frame(4,1);q.offer(first);val writing=q.take()!!
  val queued=frame(4,2);assertNotSame(writing.bytes,queued.bytes);q.offer(queued)
  assertEquals(1,writing.bytes[0].toInt())
  val replacement=frame(4,3);q.offer(replacement)
  val reused=frame(3,4);assertSame(queued.bytes,reused.bytes)
  q.release(reused);q.release(writing);q.close()
 }

 @Test fun suspensionClearsSparesAndRetiresEarlierWriterBuffers(){
  val q=VideoSendQueue({})
  fun frame()=q.copyFrame(4,1,ByteBuffer.wrap(byteArrayOf(7)),1)
  val active=frame();q.offer(active);val writing=q.take()!!
  val spare=frame();q.release(spare);q.suspendCapture(1)
  q.release(writing);assertEquals(8,q.take()!!.kind)
  q.offer(p(1))
  val fresh=frame();assertNotSame(active.bytes,fresh.bytes);assertNotSame(spare.bytes,fresh.bytes)
  q.release(fresh);q.close()
 }

 @Test fun nearbyFrameSizesShareStorageButLargeKeyframesDoNotStayInThePool(){
  val q=VideoSendQueue({})
  fun frame(bytes:Int)=q.copyFrame(4,1,ByteBuffer.allocate(bytes),bytes)
  val first=frame(20*1024);q.release(first)
  val smaller=frame(16*1024);assertSame(first.bytes,smaller.bytes);assertEquals(16*1024,smaller.length)
  q.release(smaller)
  val large=frame(512*1024);q.release(large)
  val nextLarge=frame(512*1024);assertNotSame(large.bytes,nextLarge.bytes)
  q.release(nextLarge);q.close()
 }
}
