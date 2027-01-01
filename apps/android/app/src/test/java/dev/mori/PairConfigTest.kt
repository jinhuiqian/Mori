package dev.mori
import org.junit.Assert.*
import org.junit.Test
class PairConfigTest {
 private val valid="mori://pair?host=192.168.2.106&port=32641&pin="+"AB".repeat(32)+"&token="+"CD".repeat(32)
 private fun rejected(input:String,expected:String){try{PairConfig.parse(input);fail("Must reject")}catch(e:BridgeFailure){assertEquals(expected,e.code)}}
 @Test fun realLan(){assertEquals("192.168.2.106",PairConfig.parse(valid).host)}
 @Test fun proxyAdapter(){rejected(valid.replace("192.168.2.106","198.18.0.1"),"PAIR_NOT_LAN")}
 @Test fun vpnAdapter(){rejected(valid.replace("192.168.2.106","100.94.164.87"),"PAIR_NOT_LAN")}
 @Test fun malformedOctet(){rejected(valid.replace("192.168.2.106","192.168.bad.2.106"),"PAIR_NOT_LAN")}
 @Test fun invalidQr(){rejected("https://example.com","PAIR_WRONG_APP")}
 @Test fun missingPin(){rejected(valid.substringBefore("&pin="),"PAIR_CERT")}
 @Test fun missingToken(){rejected(valid.substringBefore("&token="),"PAIR_TOKEN")}
 @Test fun duplicateParameter(){rejected(valid+"&host=10.0.0.1","PAIR_INVALID")}
 @Test fun wrongPort(){rejected(valid.replace("32641","80"),"PAIR_PORT")}
 @Test fun whitespace(){assertEquals("192.168.2.106",PairConfig.parse("\n$valid \n").host)}
 @Test fun noCredentialInToString(){assertFalse(PairConfig.parse(valid).toString().contains("CD".repeat(32)))}
}
