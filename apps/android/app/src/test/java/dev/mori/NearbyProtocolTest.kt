package dev.mori
import org.junit.Test
import org.junit.Assert.*
class NearbyProtocolTest{
 @Test fun comparisonMatchesWindowsVector(){assertEquals("99EF 1D9C 0D3E F56F",NearbyProtocol.comparison("A".repeat(64),"C".repeat(64),"D".repeat(64),"E".repeat(64)))}
 @Test fun changedCertificateCannotKeepComparison(){assertNotEquals(NearbyProtocol.comparison("A".repeat(64),"C".repeat(64),"D".repeat(64),"E".repeat(64)),NearbyProtocol.comparison("B".repeat(64),"C".repeat(64),"D".repeat(64),"E".repeat(64)))}
 @Test fun discoveryIsStrictAndLocal(){val nonce="A".repeat(64);val reply="FND1|A|$nonce|32641|UEM=";assertEquals("PC",NearbyProtocol.parse("192.168.2.3",nonce,reply)?.name);assertNull(NearbyProtocol.parse("8.8.8.8",nonce,reply));assertNull(NearbyProtocol.parse("192.168.2.3","B".repeat(64),reply));assertNull(NearbyProtocol.parse("192.168.2.3",nonce,reply.replace("32641","0")));assertNull(NearbyProtocol.parse("192.168.2.3",nonce,reply+"|extra"))}
 @Test fun deviceNameCannotInjectControlCharacters(){assertEquals("AB",NearbyProtocol.clean("A\n\u202eB"));assertEquals(40,NearbyProtocol.clean("X".repeat(100)).length)}
 @Test fun phoneIdentityIsStableAndScopedToTheComputer(){
  val pin="A".repeat(64)
  val identity=NearbyProtocol.phoneIdentity("abcdef",pin)
  assertTrue(NearbyProtocol.hex(identity!!))
  assertEquals(identity,NearbyProtocol.phoneIdentity("0000000000ABCDEF",pin))
  assertNotEquals(identity,NearbyProtocol.phoneIdentity("abcdef","B".repeat(64)))
  assertNotEquals(identity,NearbyProtocol.phoneIdentity("abcdee",pin))
  assertNull(NearbyProtocol.phoneIdentity(null,pin))
  assertNull(NearbyProtocol.phoneIdentity("0000000000000000",pin))
 }
 @Test fun subnetUnicastFallbackCoversLocalSlash24ExcludingSelf(){
  val self=java.net.InetAddress.getByName("192.168.2.105") as java.net.Inet4Address
  val peers=LanDiscovery.subnetPeersFor(self,24).map{it.hostAddress}
  assertEquals(253,peers.size)
  assertTrue("192.168.2.106" in peers)
  assertTrue("192.168.2.1" in peers)
  assertFalse("192.168.2.105" in peers)
  assertFalse("192.168.2.0" in peers)
  assertFalse("192.168.2.255" in peers)
  assertTrue(LanDiscovery.subnetPeersFor(self,16).isEmpty())
 }
}
