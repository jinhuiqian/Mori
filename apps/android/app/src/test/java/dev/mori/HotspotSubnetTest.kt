package dev.mori

import org.junit.Assert.*
import org.junit.Test

class HotspotSubnetTest {
    private fun ip(value: String) = requireNotNull(HotspotSubnet.literalAddress(value))

    @Test fun hotspotUsesReportedPrefixForDiscoveryAndPeerLimits() {
        val subnet = requireNotNull(HotspotSubnet.from("ap0", ip("192.168.172.129"), 26))
        assertEquals("192.168.172.191", subnet.broadcast.hostAddress)
        assertTrue(subnet.containsPeer("192.168.172.130"))
        assertFalse(subnet.containsPeer("192.168.172.128"))
        assertFalse(subnet.containsPeer("192.168.172.129"))
        assertFalse(subnet.containsPeer("192.168.172.191"))
        assertFalse(subnet.containsPeer("192.168.172.192"))
        assertFalse(subnet.containsPeer("192.168.1.20"))
        assertFalse(subnet.containsPeer("255.255.255.255"))
    }

    @Test fun hotspotDoesNotUsePublicAddressesOrResolveComputerNames() {
        assertNull(HotspotSubnet.from("ap0", ip("8.8.8.8"), 24))
        assertNull(HotspotSubnet.from("ap0", ip("172.20.1.1"), 8))
        assertNull(HotspotSubnet.from("ap0", ip("192.168.1.1"), 32))
        assertNull(HotspotSubnet.from("ap0", ip("10.8.0.0"), 24))
        assertNull(HotspotSubnet.literalAddress("pc.local"))
        assertNull(HotspotSubnet.literalAddress("192.168.1.256"))
        assertNull(HotspotSubnet.literalAddress("::ffff:192.168.1.2"))
    }

    @Test fun hotspotWorksWithPrivateSubnetsOtherThan192168() {
        val subnet = requireNotNull(HotspotSubnet.from("wlan1", ip("172.22.8.1"), 23))
        assertEquals("172.22.9.255", subnet.broadcast.hostAddress)
        assertTrue(subnet.containsPeer("172.22.9.240"))
        assertFalse(subnet.containsPeer("172.22.10.1"))
    }

    @Test fun legacyDownstreamSignalSelectsWifiInterfaceNamesOnly() {
        assertEquals(setOf("wlan1", "swlan0", "ap0"),
            HotspotNetworks.legacyWifiInterfaces(listOf("wlan1", "swlan0", "ap0",
                "rmnet0", "usb0", "rndis0", "bt-pan", "tun0", "wlan1.other")))
    }
}
