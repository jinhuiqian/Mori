package dev.mori

import android.annotation.TargetApi
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.TetheringInterface
import android.net.TetheringManager
import android.os.Build
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.SocketException
import java.util.concurrent.Executor

internal object HotspotNetworks {
    private const val tetheringChanged = "android.net.conn.TETHER_STATE_CHANGED"
    private val legacyWifiName = Regex("(?:wlan|swlan|ap|softap)[0-9]+")

    fun watch(c: Context, executor: Executor, changed: (Set<String>) -> Unit): (() -> Unit)? {
        if (Build.VERSION.SDK_INT >= 36) {
            runCatching { Api36.watch(c, executor, changed) }.getOrNull()?.let { return it }
        }
        return runCatching { watchLegacy(c, executor, changed) }.getOrNull()
    }

    internal fun legacyWifiInterfaces(active: List<String>): Set<String> =
        active.filterTo(mutableSetOf(), legacyWifiName::matches)

    private fun watchLegacy(c: Context, executor: Executor, changed: (Set<String>) -> Unit): () -> Unit {
        // The protected system broadcast is sticky, so it also covers a hotspot opened before the app.
        val filter = IntentFilter(tetheringChanged)
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                if (intent.action != tetheringChanged) return
                val interfaces = legacyWifiInterfaces(
                    intent.getStringArrayListExtra("tetherArray").orEmpty(),
                )
                executor.execute { changed(interfaces) }
            }
        }
        if (Build.VERSION.SDK_INT >= 33) c.registerReceiver(receiver, filter, Context.RECEIVER_EXPORTED)
        else c.registerReceiver(receiver, filter)
        return { c.unregisterReceiver(receiver) }
    }

    fun subnets(interfaces: Set<String>): List<HotspotSubnet> =
        interfaces.sorted().flatMap { name ->
            try {
                val network = NetworkInterface.getByName(name)
                if (network == null || !network.isUp) emptyList()
                else network.interfaceAddresses.mapNotNull { link ->
                    val ip = link.address as? Inet4Address ?: return@mapNotNull null
                    HotspotSubnet.from(name, ip, link.networkPrefixLength.toInt())
                }
            } catch (_: SocketException) {
                emptyList()
            }
        }

    @TargetApi(36)
    private object Api36 {
        fun watch(c: Context, executor: Executor, changed: (Set<String>) -> Unit): (() -> Unit)? {
            val manager = c.getSystemService(TetheringManager::class.java) ?: return null
            val callback = object : TetheringManager.TetheringEventCallback {
                override fun onTetheredInterfacesChanged(interfaces: Set<TetheringInterface>) {
                    changed(interfaces.filter { it.type == TetheringManager.TETHERING_WIFI }
                        .mapTo(mutableSetOf()) { it.`interface` })
                }
            }
            manager.registerTetheringEventCallback(executor, callback)
            return { manager.unregisterTetheringEventCallback(callback) }
        }
    }
}
