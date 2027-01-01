package dev.mori

import org.junit.Assert.*
import org.junit.Test

class MirrorScreenPolicyTest {
 @Test fun screenOffRevokesOutputEpochWithoutRevokingRetainedProjection(){
  val p=MirrorScreenPolicy();p.grant();val active=p.state();assertTrue(p.accepts(active.epoch))
  assertTrue(p.deviceAvailable(false));val asleep=p.state();assertTrue(asleep.suspended);assertFalse(asleep.needsConsent);assertFalse(p.accepts(active.epoch))
  p.deviceAvailable(true);val resumed=p.state();assertFalse(resumed.suspended);assertTrue(p.accepts(resumed.epoch));assertFalse(p.accepts(active.epoch))
 }
 @Test fun systemRevocationWaitsForNewUserGrantAfterUnlock(){
  val p=MirrorScreenPolicy();p.grant();p.deviceAvailable(false);p.revoke();val revoked=p.state()
  assertTrue(revoked.suspended);assertTrue(revoked.needsConsent);p.deviceAvailable(true)
  assertTrue(p.state().suspended);assertFalse(p.accepts(revoked.epoch));p.grant();assertFalse(p.state().suspended);assertFalse(p.state().needsConsent)
 }
 @Test fun newGrantWhileStillLockedCannotPublishOrAcceptOldInput(){
  val p=MirrorScreenPolicy();p.grant();val old=p.state();p.deviceAvailable(false);p.revoke();p.grant()
  assertTrue(p.state().suspended);assertFalse(p.state().needsConsent);assertFalse(p.accepts(old.epoch));assertFalse(p.accepts(p.state().epoch));p.deviceAvailable(true);assertTrue(p.accepts(p.state().epoch))
 }
 @Test fun duplicatePowerChecksDoNotKeepRestartingTheCodec(){
  val p=MirrorScreenPolicy();p.grant();val active=p.state();repeat(100){assertFalse(p.deviceAvailable(true))};assertEquals(active,p.state())
  p.deviceAvailable(false);val asleep=p.state();repeat(100){assertFalse(p.deviceAvailable(false))};assertEquals(asleep,p.state())
 }
 @Test fun repeatedLockCyclesNeverAcceptAnEarlierCaptureEpoch(){
  val p=MirrorScreenPolicy();p.grant();val epochs=mutableListOf<Long>()
  repeat(100){epochs+=p.state().epoch;p.deviceAvailable(false);epochs.forEach{assertFalse(p.accepts(it))};p.deviceAvailable(true);epochs.forEach{assertFalse(p.accepts(it))};assertTrue(p.accepts(p.state().epoch))}
 }
 @Test fun privacyFenceDropsQueuedPicturePermissionAndEditorPackets(){
  val q=VideoSendQueue({});q.offer(VideoWirePacket(0,0,byteArrayOf()));q.offer(VideoWirePacket(1,0,byteArrayOf(1)));q.offer(VideoWirePacket(2,0,byteArrayOf(2)));q.offer(VideoWirePacket(4,1,byteArrayOf(4)));q.offer(VideoWirePacket(5,0,byteArrayOf(5)));q.offer(VideoWirePacket(6,0,byteArrayOf(6)))
  q.suspendCapture(1);assertEquals(0,q.poll()!!.kind);val black=q.poll()!!;assertEquals(8,black.kind);assertArrayEquals(byteArrayOf(1),black.bytes);assertNull(q.poll())
  q.offer(VideoWirePacket(3,2,byteArrayOf(3)));assertNull(q.poll());q.offer(VideoWirePacket(1,0,byteArrayOf(1)));q.offer(VideoWirePacket(2,0,byteArrayOf(2)));q.offer(VideoWirePacket(4,3,byteArrayOf(4)));assertEquals(listOf(1,2,4),generateSequence{q.poll()}.map{it.kind}.toList())
 }
 @Test fun lateCodecOutputCannotFollowItsPrivacyFence(){
  val p=MirrorScreenPolicy();val q=VideoSendQueue({});p.grant();val captured=p.state().epoch
  synchronized(p){p.deviceAvailable(false);q.suspendCapture(1)}
  synchronized(p){if(p.accepts(captured))q.offer(VideoWirePacket(4,1,byteArrayOf(4)))}
  p.deviceAvailable(true);synchronized(p){if(p.accepts(captured))q.offer(VideoWirePacket(4,2,byteArrayOf(4)))}
  assertEquals(8,q.poll()!!.kind);assertNull(q.poll())
 }
 @Test fun revokedMarkerReplacesSleepMarkerWithoutGrowingTheQueue(){val q=VideoSendQueue({});repeat(100){q.suspendCapture(1);q.suspendCapture(2)};assertArrayEquals(byteArrayOf(2),q.poll()!!.bytes);assertNull(q.poll());q.close();q.suspendCapture(1);assertNull(q.poll())}
}
