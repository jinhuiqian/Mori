package dev.mori
import org.junit.Test
import org.junit.Assert.*
class DiscoveryTest {
 private val token="AB".repeat(32);private val nonce="CD".repeat(32)
 @Test fun knownHmacVector(){assertEquals("0A40E45B9C072B5641B643A13EBE1676100E61EE847258EBA192ABD27916F549",DiscoveryProof.sign(token,"IBD1|Q|$nonce"))}
 @Test fun proofBindsNoncePortAndSecret(){val body="IBD1|A|$nonce|32641";val response="$body|${DiscoveryProof.sign(token,body)}";assertEquals(32641,DiscoveryProof.verify(token,nonce,response));assertNull(DiscoveryProof.verify("EF".repeat(32),nonce,response));assertNull(DiscoveryProof.verify(token,"AA".repeat(32),response));assertNull(DiscoveryProof.verify(token,nonce,response.replace("32641","32642")))}
 @Test fun malformedAndOversizedProofsRejected(){for(input in listOf("", "IBD1|A|$nonce|0|${"AA".repeat(32)}","x".repeat(500))){assertNull(DiscoveryProof.verify(token,nonce,input))}}
 @Test fun discoveryDoesNotCarrySecret(){val query=DiscoveryProof.query(token,nonce);assertFalse(query.contains(token));assertTrue(query.startsWith("IBD1|Q|$nonce|"))}
 @Test fun onlyPrivateIpv4Candidates(){assertTrue(DiscoveryProof.privateAddress("192.168.2.1"));assertTrue(DiscoveryProof.privateAddress("10.0.2.2"));assertFalse(DiscoveryProof.privateAddress("8.8.8.8"));assertFalse(DiscoveryProof.privateAddress("127.0.0.1"));assertFalse(DiscoveryProof.privateAddress("192.168.999.1"))}
 private fun item(code:String="123456",at:Long=1000)=PendingOtp(code,"模拟服务","stable-id",5000,at,"test-identity")
 @Test fun expiryUsesMonotonicClock(){val otp=item();assertFalse(otp.expired(60999));assertTrue(otp.expired(61000));assertTrue(otp.expired(999));assertEquals(5000,otp.sentAt)}
 @Test fun queuedCodeDeduplicatesBeforeAck(){val box=OtpOutbox();assertTrue(box.add(item(),1000));assertFalse(box.add(item(),1100));box.remove(box.first()!!);assertFalse(box.add(item(),1200));assertNull(box.first())}
 @Test fun boundedQueue(){val box=OtpOutbox();for(i in 0..7)assertTrue(box.add(item((100000+i).toString()),1000));assertFalse(box.add(item("999999"),1000))}
 @Test fun stoppedQueueHasNoReplay(){val box=OtpOutbox();val otp=item();box.add(otp,1000);box.clear();assertFalse(box.contains(otp));assertNull(box.first());assertTrue(box.add(otp,1001))}
 @Test fun delayedCallbackCannotQueueExpiredCode(){val box=OtpOutbox();assertFalse(box.add(item(),61000))}
 @Test fun debugRepresentationRedactsCode(){assertFalse(item().toString().contains("123456"));assertFalse(item().toString().contains("test-identity"))}
}
