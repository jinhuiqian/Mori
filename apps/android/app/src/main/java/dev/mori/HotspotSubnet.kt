package dev.mori

import java.net.Inet4Address
import java.net.InetAddress

/** A downstream route reported by the system Wi-Fi tethering service. */
@ConsistentCopyVisibility
internal data class HotspotSubnet private constructor(
    val interfaceName: String,
    val address: Inet4Address,
    val broadcast: Inet4Address,
    private val mask: Long,
    private val network: Long,
) {
    fun containsPeer(address: InetAddress): Boolean {
        if (address !is Inet4Address) return false
        val ip = address.number()
        return (ip and mask) == network && ip != network &&
            address != this.address && address != broadcast
    }

    fun containsPeer(host: String): Boolean =
        literalAddress(host)?.let(::containsPeer) == true

    companion object {
        fun from(interfaceName: String, address: Inet4Address, prefix: Int): HotspotSubnet? {
            val ip = address.number()
            val privatePrefix = when {
                ip shr 24 == 10L -> 8
                ip shr 20 == 0xac1L -> 12
                ip shr 16 == 0xc0a8L -> 16
                else -> return null
            }
            if (prefix !in privatePrefix..30) return null
            val mask = (0xffffffffL shl (32 - prefix)) and 0xffffffffL
            val network = ip and mask
            val broadcast = network or (mask xor 0xffffffffL)
            if (ip == network || ip == broadcast) return null
            val bytes = ByteArray(4) { index -> (broadcast shr ((3 - index) * 8)).toByte() }
            return HotspotSubnet(interfaceName, address, InetAddress.getByAddress(bytes) as Inet4Address, mask, network)
        }

        fun literalAddress(host: String): Inet4Address? {
            val parts = host.split('.', limit = 5)
            if (parts.size != 4) return null
            val bytes = ByteArray(4)
            parts.forEachIndexed { index, part ->
                if (part.length !in 1..3 || part.any { it !in '0'..'9' }) return null
                val value = part.toInt()
                if (value !in 0..255) return null
                bytes[index] = value.toByte()
            }
            return InetAddress.getByAddress(bytes) as Inet4Address
        }

        private fun Inet4Address.number(): Long =
            address.fold(0L) { value, octet -> (value shl 8) or (octet.toLong() and 255) }
    }
}
