package dev.mori

import android.os.Build
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NoRouteToHostException
import java.net.ServerSocket
import java.util.Base64
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test

/** Run with an active Wi-Fi hotspot on a dedicated Android 16 test device. */
class HotspotRouteDeviceTest {
    @Test fun detectsActiveTetheringAndBindsToItsAddress() {
        val c = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(Build.VERSION.SDK_INT >= 36)
        assumeTrue(InstrumentationRegistry.getArguments().getString("hotspotTest") == "1")
        PeerNetworkMonitor.start(c)
        try {
            val end = SystemClock.elapsedRealtime() + 12000
            while (PeerNetworkMonitor.hotspots().isEmpty() && SystemClock.elapsedRealtime() < end) {
                Thread.sleep(100)
            }
            val subnets = PeerNetworkMonitor.hotspots()
            assertTrue("The system did not report a usable Wi-Fi tethering subnet.", subnets.isNotEmpty())
            assertTrue(PeerNetworkMonitor.available(c))
            val subnet = subnets.first()
            val bytes = subnet.broadcast.address.map { it.toInt() and 255 }
            val testPeer = (1..2).map { offset ->
                (bytes.take(3) + (bytes.last() - offset)).joinToString(".")
            }.first(subnet::containsPeer)
            Bridge.networkSocket(c, testPeer).use { socket ->
                assertTrue(socket.isBound)
                assertEquals(subnet.address, socket.localAddress)
            }
            if (PeerNetworkMonitor.wifi(c) == null) {
                try {
                    Bridge.networkSocket(c, "203.0.113.2").close()
                    fail("An off-link address must not receive a hotspot socket.")
                } catch (_: NoRouteToHostException) {
                    // A remembered address outside the new subnet triggers rediscovery.
                }
            }
        } finally {
            PeerNetworkMonitor.stop()
        }
    }

    @Test fun hotspotSocketsCarryNearbyPairedDiscoveryAndTcp() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val c = instrumentation.targetContext
        val host = InstrumentationRegistry.getArguments().getString("hotspotPeer").orEmpty()
        val peer = HotspotSubnet.literalAddress(host)
        assumeTrue(Build.VERSION.SDK_INT >= 36 && peer != null)
        requireNotNull(peer)
        PeerNetworkMonitor.start(c)
        try {
            val end = SystemClock.elapsedRealtime() + 12000
            while (PeerNetworkMonitor.hotspots().isEmpty() && SystemClock.elapsedRealtime() < end) {
                Thread.sleep(100)
            }
            val route = PeerNetworkMonitor.hotspots().first { it.containsPeer(peer) }
            val token = "AB".repeat(32)
            val pin = "BC".repeat(32)
            DatagramSocket(InetSocketAddress(peer, 0)).use { server ->
                val nearby = respond(server, route.address) { query ->
                    assertEquals("FND1", query[0])
                    val name = Base64.getEncoder().encodeToString("Hotspot test computer".toByteArray())
                    "FND1|A|${query[2]}|32641|$name"
                }
                assertEquals(host, NearbyConnect.discover(c, setOf(host), server.localPort).single().host)
                nearby.get(5, TimeUnit.SECONDS)

                val paired = respond(server, route.address) { query ->
                    assertEquals("IBD1", query[0])
                    assertEquals(DiscoveryProof.query(token, query[2]), query.joinToString("|"))
                    val answer = "IBD1|A|${query[2]}|32641"
                    "$answer|${DiscoveryProof.sign(token, answer)}"
                }
                val original = PairConfig("192.168.1.2", 32641, pin, token)
                assertEquals(original.copy(host = host),
                    PeerConnector.discover(c, original, setOf(host), server.localPort).single())
                paired.get(5, TimeUnit.SECONDS)
            }
            ServerSocket(0, 1, peer).use { server ->
                val received = CompletableFuture.runAsync {
                    server.soTimeout = 5000
                    server.accept().use { client ->
                        assertEquals(route.address, client.inetAddress)
                        client.getOutputStream().write(9)
                    }
                }
                Bridge.networkSocket(c, host).use { socket ->
                    socket.connect(InetSocketAddress(peer, server.localPort), 3000)
                    socket.soTimeout = 3000
                    assertEquals(9, socket.getInputStream().read())
                }
                received.get(5, TimeUnit.SECONDS)
            }
        } finally {
            PeerNetworkMonitor.stop()
        }
    }

    private fun respond(
        server: DatagramSocket,
        expectedSource: InetAddress,
        reply: (List<String>) -> String,
    ): CompletableFuture<Void> = CompletableFuture.runAsync {
        server.soTimeout = 5000
        val packet = DatagramPacket(ByteArray(512), 512)
        server.receive(packet)
        assertEquals(expectedSource, packet.address)
        val request = String(packet.data, 0, packet.length, Charsets.US_ASCII).split('|')
        val bytes = reply(request).toByteArray(Charsets.US_ASCII)
        server.send(DatagramPacket(bytes, bytes.size, packet.socketAddress))
    }
}
