package dev.mori
import org.junit.Assert.*
import org.junit.Test
class RecoveryPolicyTest {
 @Test fun restorePreviouslyEnabled(){assertTrue(RecoveryPolicy.shouldRestore(true,true,true))}
 @Test fun respectExplicitStop(){assertFalse(RecoveryPolicy.shouldRestore(false,true,true))}
 @Test fun noUnpairedService(){assertFalse(RecoveryPolicy.shouldRestore(true,false,true))}
 @Test fun noPermissionLoop(){assertFalse(RecoveryPolicy.shouldRestore(true,true,false))}
 @Test fun connectedForegroundMayDeliverOtpWithoutEnablingBackground(){
  assertTrue(RecoveryPolicy.canDeliverOtp(foreground=true,backgroundEnabled=false))
  assertFalse(RecoveryPolicy.canDeliverOtp(foreground=false,backgroundEnabled=false))
 }
 @Test fun optedInBackgroundMayDeliverOtp(){
  assertTrue(RecoveryPolicy.canDeliverOtp(foreground=false,backgroundEnabled=true))
 }
 @Test fun preservesTheDirectWifiPathDuringUnrelatedChanges(){
  val subnet=HotspotSubnet.from("wlan0",HotspotSubnet.literalAddress("192.168.10.5")!!,24)!!
  val hotspot=HotspotSubnet.from("ap0",HotspotSubnet.literalAddress("192.168.20.1")!!,24)!!
  val wifi=WifiLan(17L,"gateway-1",listOf(subnet))
  val before=PeerLanSnapshot(wifi)
  val after=PeerLanSnapshot(wifi.copy(fingerprint="gateway-2"),listOf(hotspot))
  assertFalse(before.pathChanged("192.168.10.23",after))
  assertTrue(before.pathChanged("192.168.30.23",after))
  assertTrue(before.pathChanged("192.168.10.23",PeerLanSnapshot(wifi.copy(handle=18L))))
  assertTrue(before.pathChanged("192.168.10.23",PeerLanSnapshot()))
 }
 @Test fun hotspotChangeOnlyAffectsPeersUsingIt(){
  val subnet=HotspotSubnet.from("wlan0",HotspotSubnet.literalAddress("192.168.10.5")!!,24)!!
  val old=HotspotSubnet.from("ap0",HotspotSubnet.literalAddress("192.168.20.1")!!,24)!!
  val replacement=HotspotSubnet.from("ap0",HotspotSubnet.literalAddress("192.168.21.1")!!,24)!!
  val wifi=WifiLan(17L,"wifi",listOf(subnet))
  val before=PeerLanSnapshot(wifi,listOf(old))
  val after=PeerLanSnapshot(wifi,listOf(replacement))
  assertFalse(before.pathChanged("192.168.10.23",after))
  assertTrue(before.pathChanged("192.168.20.23",after))
 }
}
