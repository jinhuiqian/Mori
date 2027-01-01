package dev.mori
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File
import java.util.UUID
import org.json.JSONObject

class InteropTest {
 @Test(timeout=45000) fun savedPairToAndroidToWindowsTls(){
  if(System.getenv("MORI_TEST_JVM_LOOPBACK")=="1"){
   val host=File(checkNotNull(System.getenv("MORI_RUST_TEST_HOST")))
   check(host.isFile && host.isAbsolute){"Build the Rust Windows test host first"}
   val server=ProcessBuilder(host.absolutePath,"--ignored","--exact","--nocapture","--test-threads=1",
       "workspace::desktop::link::tests::android_jvm_peer")
       .redirectError(ProcessBuilder.Redirect.INHERIT).start()
   try {
    val pipe=server.inputStream.bufferedReader(Charsets.UTF_8)
    fun frame(tag:String):String{
     repeat(16){
      val line=pipe.readLine()?:error("Rust peer stopped before $tag")
      if(line.contains(tag))return line.substringAfter(tag)
     }
     error("No $tag frame")
    }
    val pairing=frame("MORI_PAIR ")
    val config = PairConfig.parse(pairing).copy(host="127.0.0.1")
    verifyTransport(config)
    val offered=Transport.open(config,timeout=6000).use { socket ->
        Transport.write(socket,Transport.request(config,"update_watch"))
        val update=Transport.read(socket)
        assertEquals("update",update.getString("reason"))
        update.getJSONArray("files").getJSONObject(0)
    }
    checkFiles(config, offered)
   } finally {
    server.outputStream.close()
    if(!server.waitFor(5,java.util.concurrent.TimeUnit.SECONDS)) {
     server.destroyForcibly()
     fail("Test host did not stop")
    }
    assertEquals(0,server.exitValue())
   }
   return
  }
  val path=System.getenv("MORI_FIXTURE");assumeTrue("Set MORI_FIXTURE for actual Windows interop",!path.isNullOrBlank())
  val decoded=File(path!!,"interop-pair.txt").readText()
  verifyTransport(PairConfig.parse(decoded).copy(port=32649))
 }

 private fun checkFiles(config: PairConfig, offered: JSONObject) {
  check(config.host == "127.0.0.1")
  val payload = ByteArray(131101) { (it % 251).toByte() }
  fun digest(length: Int) = hashPrefix(payload.inputStream(), length.toLong())
  val sha = digest(payload.size)
  val name = transferCopyName("报价:核对?" + "A".repeat(182) + "_v12.xlsx")
  assertEquals(180, name.length)
  assertTrue(name.endsWith("_v12.xlsx"))

  fun upload(id: String, start: Int, stopAt: Int = payload.size, duplicate: Boolean = false): String {
   val flow = TransferFlow(payload.size.toLong())
   val meta = JSONObject().put("name",name).put("id",id)
    .put("size",payload.size).put("sha256",sha)
   return Transport.open(config, timeout=6000).use { socket ->
    Transport.write(socket, Transport.request(config,"file_send").put("file",meta))
    var reply = Transport.read(socket)
    if (!duplicate) {
     assertEquals("file_ready",reply.getString("reason"))
     assertEquals(start,reply.getInt("offset"))
     assertEquals(digest(start),reply.getString("prefixSha256"))
     assertTrue(flow.ready(reply) { offset -> digest(offset.toInt()) })
     assertEquals(start.toLong(), flow.offset)
     socket.outputStream.write(payload,start,stopAt-start)
     flow.record(stopAt-start, 500)
     socket.outputStream.flush()
     if (stopAt < payload.size) return@use ""
     flow.flushed()
     reply = Transport.read(socket)
    }
    assertEquals("file_saved",reply.getString("reason"))
    assertEquals(duplicate,reply.getBoolean("duplicate"))
    flow.receipt(reply, sha)
    assertEquals(sha,reply.getString("sha256"))
    assertEquals(payload.size,reply.getInt("size"))
    reply.getString("name")
   }
  }
  val first = UUID.randomUUID().toString().replace("-","")
  upload(first,0,stopAt=8193)
  assertEquals(name,upload(first,8193))
  assertEquals(name,upload(first,0,duplicate=true))
  val second = UUID.randomUUID().toString().replace("-","")
  val suffixed = upload(second,0)
  assertNotEquals(name,suffixed)
  assertEquals(suffixed,upload(second,0,duplicate=true))
  assertTrue(suffixed.length <= 180 && suffixed.endsWith("_v12 (1).xlsx"))

  val transferId = offered.getString("id")
  val copyName = offered.getString("name")
  assertTrue(copyName.toByteArray().size <= 255 && copyName.endsWith("_v12.xlsx"))
  assertEquals(sha,offered.getString("sha256"))
  val offset = 16385
  val download = TransferFlow(payload.size.toLong())
  assertFalse(download.fetch(true, offset.toLong()))
  Transport.open(config, timeout=6000).use { socket ->
   Transport.write(socket, Transport.request(config, "file_fetch").put("transferId",transferId)
    .put("offset",offset).put("prefixSha256",digest(offset)))
   val reply = Transport.read(socket)
   assertEquals("file_download",reply.getString("reason"))
   assertEquals(offset,reply.getInt("offset"))
   assertTrue(download.download(reply, sha))
   val rest = socket.inputStream.readNBytes(payload.size-offset)
   assertArrayEquals(payload,payload.copyOfRange(0,offset)+rest)
   download.record(rest.size, 500); download.flushed()
   assertTrue(download.verified(matchingDigest=true,currentPeer=true))
  }
  repeat(2) {
   Transport.open(config, timeout=6000).use { socket ->
    Transport.write(socket, Transport.request(config, "file_result").put("transferId",transferId)
     .put("sha256",sha).put("success",true))
    assertEquals("file_confirmed",Transport.read(socket).getString("reason"))
   }
  }
 }

 private fun verifyTransport(config:PairConfig){
  assertEquals("pong",Transport.send(config,"","",false,ping=true))
  val code=(100000+java.security.SecureRandom().nextInt(900000)).toString()
  assertEquals("accepted",Transport.send(config,code,"跨端模拟",true))
  assertEquals("duplicate",Transport.send(config,code,"跨端模拟",true))
  try{Transport.send(config.copy(token="EF".repeat(32)),"","",false,ping=true);fail("invalid token accepted")}catch(e:BridgeFailure){assertEquals("AUTH_REJECTED",e.code)}
  try{Transport.send(config.copy(pin="00".repeat(32)),"","",false,ping=true);fail("wrong cert accepted")}catch(e:javax.net.ssl.SSLException){}
 }
}
