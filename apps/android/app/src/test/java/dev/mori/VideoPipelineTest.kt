package dev.mori
import org.junit.Test
import org.junit.Assert.*
import org.json.JSONObject

class VideoPipelineTest {
 private fun command(phase:String,seq:Int,id:Int=1)=JSONObject().put("kind","pointer").put("phase",phase).put("sequence",seq).put("pointerId",id).put("generation",1)
 @Test fun movesCollapseButClickBoundariesAndReleasesSurvive() {
  val work=java.util.ArrayDeque<()->Unit>();val events=mutableListOf<JSONObject>()
  val q=PointerInbox({work.add(it)},{events.add(it)})
  q.offer(command("down",1));for(i in 2..1000)q.offer(command("move",i));q.offer(command("up",1001))
  q.offer(command("down",1,2));q.offer(command("cancel",2,2))
  assertEquals(1,work.size);while(work.isNotEmpty())work.removeFirst()()
  assertEquals(listOf("down","move","up","down","cancel"),events.map{it.getString("phase")})
  assertEquals(1000,events[1].getInt("sequence"));assertEquals(998,q.coalesced)
 }
 @Test fun staleMoveCannotReplaceLatestAndCloseDropsPending() {
  val work=java.util.ArrayDeque<()->Unit>();val events=mutableListOf<JSONObject>();val q=PointerInbox({work.add(it)},{events.add(it)})
  q.offer(command("move",4));q.offer(command("move",3));while(work.isNotEmpty())work.removeFirst()()
  assertEquals(4,events.single().getInt("sequence"))
  q.offer(command("down",5));q.close();while(work.isNotEmpty())work.removeFirst()();assertEquals(1,events.size)
 }
 @Test fun discreteBacklogFailsInsteadOfSilentlyLosingRelease() {
  val q=PointerInbox({},{})
  repeat(64){q.offer(command("down",it,it))}
  try { q.offer(command("up",100));fail("must reject an overloaded session") } catch(_:java.io.IOException){}
 }
 @Test fun packetIsFlushedImmediatelyAndWireFormatIsUnchanged() {
  var writes=0;val sink=object:java.io.ByteArrayOutputStream(){override fun write(b:ByteArray,off:Int,len:Int){writes++;super.write(b,off,len)}}
  val writer=VideoPacketWriter(sink);val bytes=ByteArray(4000){it.toByte()};writer.write(VideoWirePacket(4,12345,bytes))
  assertEquals(1,writes);val input=java.io.DataInputStream(java.io.ByteArrayInputStream(sink.toByteArray()))
  assertEquals(4000,input.readInt());assertEquals(4,input.readInt());assertEquals(12345L,input.readLong());assertArrayEquals(bytes,input.readBytes())
 }
 @Test fun largeKeyframeIsNotTruncatedByWriteBuffer() {
  val sink=java.io.ByteArrayOutputStream();val bytes=ByteArray(180000){(it*3).toByte()};VideoPacketWriter(sink).write(VideoWirePacket(4,9,bytes))
  assertEquals(bytes.size+16,sink.size());assertArrayEquals(bytes,sink.toByteArray().copyOfRange(16,sink.size()))
 }
 @Test fun writerSendsOnlyTheBytesInTheFrame() {
  val sink=java.io.ByteArrayOutputStream()
  val buffer=byteArrayOf(1,2,3,9,9,9)
  VideoPacketWriter(sink).write(VideoWirePacket(3,10,buffer,length=3))
  val input=java.io.DataInputStream(java.io.ByteArrayInputStream(sink.toByteArray()))
  assertEquals(3,input.readInt());assertEquals(3,input.readInt());assertEquals(10L,input.readLong())
  assertArrayEquals(byteArrayOf(1,2,3),input.readBytes())
 }
 @Test fun cadenceSeparatesIdleFromMotionAndResetsAcrossConfiguration() {
  val c=VideoCadence();for(i in 1..10)c.frame(i*16667L,i*16667L+5000)
  assertEquals(16L,c.source.p95());assertEquals(16L,c.output.p95());c.frame(2000000,2005000);assertEquals(1,c.idleGaps)
  c.reset();c.frame(4000000,4005000);assertEquals(1,c.idleGaps)
 }
 @Test fun phaseTimingsRetainShortSpikesButStayBounded(){val t=VideoTimings(3);t.add(1);t.add(370);t.add(2);assertEquals(370L,t.max());t.add(3);t.add(4);assertEquals(4L,t.max());t.add(-1);t.add(10001);assertEquals(4L,t.max());t.clear();assertEquals(0L,t.max())}
}
