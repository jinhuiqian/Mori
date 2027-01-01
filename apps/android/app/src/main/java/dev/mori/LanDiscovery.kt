package dev.mori

import android.content.Context
import android.net.ConnectivityManager
import android.os.SystemClock
import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketTimeoutException

/** Shared packet transport for both discovery protocols. Authentication lives in their parsers. */
internal object LanDiscovery {
    private data class Channel(val socket: DatagramSocket, val hotspot: HotspotSubnet?)

    fun exchange(
        c: Context,
        message: ByteArray,
        ports: Set<Int>,
        targets: Set<String>?,
        timeoutMs: Long,
        packetSize: Int,
        fallbackSubnetUnicastPort: Int? = null,
        hasMatch: () -> Boolean = { false },
        receive: (String, String) -> Boolean,
    ) {
        val channels = mutableListOf<Channel>()
        val wifi = PeerNetworkMonitor.wifi(c)
        val hotspots = PeerNetworkMonitor.hotspots()
        val explicit = targets?.mapNotNull(HotspotSubnet::literalAddress)
        try {
            if (wifi != null) {
                val manager = c.getSystemService(ConnectivityManager::class.java)
                val destinations = explicit ?: buildList<InetAddress> {
                    add(InetAddress.getByAddress(byteArrayOf(-1, -1, -1, -1)))
                    manager.getLinkProperties(wifi)?.linkAddresses?.forEach { link ->
                        val ip = link.address as? Inet4Address ?: return@forEach
                        HotspotSubnet.from("", ip, link.prefixLength)?.let { add(it.broadcast) }
                    }
                }
                launch(channels, null, message, ports, destinations) { socket ->
                    wifi.bindSocket(socket)
                    socket.bind(InetSocketAddress(0))
                }
            }
            for (subnet in hotspots) {
                val destinations = explicit?.filter(subnet::containsPeer) ?: listOf(subnet.broadcast)
                launch(channels, subnet, message, ports, destinations) { socket ->
                    socket.bind(InetSocketAddress(subnet.address, 0))
                }
            }

            val broadcastWindow = if (fallbackSubnetUnicastPort != null && explicit == null && wifi != null) {
                minOf(timeoutMs, 1100L)
            } else {
                timeoutMs
            }
            val done = collect(channels, broadcastWindow, packetSize, receive)
            // Ignore unrelated/malformed replies. Only the protocol parser
            // can tell whether a computer actually answered this request.
            if (!done && fallbackSubnetUnicastPort != null && explicit == null && wifi != null && !hasMatch()) {
                val unicastTargets = wifiSubnetPeers(c, wifi)
                if (unicastTargets.isNotEmpty()) {
                    val unicastChannels = mutableListOf<Channel>()
                    try {
                        launch(unicastChannels, null, message, setOf(fallbackSubnetUnicastPort), unicastTargets) { socket ->
                            wifi.bindSocket(socket)
                            socket.bind(InetSocketAddress(0))
                        }
                        collect(unicastChannels, 900L, packetSize, receive)
                    } finally {
                        unicastChannels.forEach { it.socket.close() }
                    }
                }
            }
        } finally {
            channels.forEach { it.socket.close() }
        }
    }

    private fun collect(
        channels: List<Channel>,
        timeoutMs: Long,
        packetSize: Int,
        receive: (String, String) -> Boolean,
    ): Boolean {
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        var packets = 0
        while (packets < 32 && channels.any { !it.socket.isClosed } &&
            SystemClock.elapsedRealtime() < deadline) {
            for (channel in channels) {
                val remaining = deadline - SystemClock.elapsedRealtime()
                if (remaining <= 0 || packets >= 32) return false
                if (channel.socket.isClosed) continue
                val packet = DatagramPacket(ByteArray(packetSize), packetSize)
                try {
                    channel.socket.soTimeout = minOf(120L, remaining).toInt()
                    channel.socket.receive(packet)
                } catch (_: SocketTimeoutException) {
                    continue
                } catch (_: IOException) {
                    channel.socket.close()
                    continue
                }
                packets++
                if (channel.hotspot?.containsPeer(packet.address) == false) continue
                val host = packet.address.hostAddress ?: continue
                if (!DiscoveryProof.privateAddress(host)) continue
                if (receive(host, String(packet.data, 0, packet.length, Charsets.US_ASCII))) return true
            }
        }
        return false
    }

    internal fun subnetPeersFor(address: Inet4Address, prefixLength: Int): List<InetAddress> {
        if (prefixLength !in 24..30) return emptyList()
        val raw = address.address
        val self = ((raw[0].toLong() and 255) shl 24) or
            ((raw[1].toLong() and 255) shl 16) or
            ((raw[2].toLong() and 255) shl 8) or
            (raw[3].toLong() and 255)
        val mask = (0xffffffffL shl (32 - prefixLength)) and 0xffffffffL
        val network = self and mask
        val broadcast = network or (mask xor 0xffffffffL)
        if (self == network || self == broadcast) return emptyList()
        val hostCount = (broadcast - network - 1).toInt()
        if (hostCount !in 1..254) return emptyList()
        val peers = ArrayList<InetAddress>(hostCount)
        var ip = network + 1
        while (ip < broadcast) {
            if (ip != self) {
                val bytes = byteArrayOf(
                    ((ip shr 24) and 255).toByte(),
                    ((ip shr 16) and 255).toByte(),
                    ((ip shr 8) and 255).toByte(),
                    (ip and 255).toByte(),
                )
                peers.add(InetAddress.getByAddress(bytes))
            }
            ip++
        }
        return peers
    }

    private fun wifiSubnetPeers(c: Context, wifi: android.net.Network): List<InetAddress> {
        val manager = c.getSystemService(ConnectivityManager::class.java) ?: return emptyList()
        val links = manager.getLinkProperties(wifi)?.linkAddresses ?: return emptyList()
        val result = ArrayList<InetAddress>()
        for (link in links) {
            val ip = link.address as? Inet4Address ?: continue
            val host = ip.hostAddress ?: continue
            if (!DiscoveryProof.privateAddress(host)) continue
            result.addAll(subnetPeersFor(ip, link.prefixLength))
            if (result.size >= 254) break
        }
        return result
    }

    private fun launch(
        channels: MutableList<Channel>,
        subnet: HotspotSubnet?,
        message: ByteArray,
        ports: Set<Int>,
        destinations: List<InetAddress>,
        bind: (DatagramSocket) -> Unit,
    ) {
        if (destinations.isEmpty()) return
        val socket = try { DatagramSocket(null) } catch (_: IOException) { return }
        var started = false
        try {
            bind(socket)
            socket.broadcast = true
            for (destination in destinations.distinct()) {
                for (port in ports) {
                    try {
                        socket.send(DatagramPacket(message, message.size, destination, port))
                        started = true
                    } catch (_: IOException) {
                        // The other interface may still work while this one is changing.
                    }
                }
            }
        } catch (_: IOException) {
            return
        } finally {
            if (!started) socket.close()
        }
        if (started) channels.add(Channel(socket, subnet))
    }
}
