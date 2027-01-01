package dev.mori

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock

internal data class PeerLink(val peer:String="",val generation:Long=0,val connected:Boolean=false,val error:String="")

internal object ConnectionHealth {
 private var lastRetry=0L
 fun snapshot(c:Context):Map<String,Any> {
  val peer=runCatching{transferPeer(c)}.getOrDefault("")
  val paired=Bridge.paired(c)&&peer.isNotEmpty()
  val network=PeerNetworkMonitor.available(c)
  val watch=UpdateManager.connection
  val sync=CompanionLink.connectedTo(c)
  val allowed=(Build.VERSION.SDK_INT<33||c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS)==PackageManager.PERMISSION_GRANTED)&&c.getSystemService(NotificationManager::class.java).areNotificationsEnabled()
  return LinkPresentation.snapshot(
   peer, Bridge.presentationGeneration.get(), paired, network, watch, sync,
   watch.connected&&sync&&BackgroundSyncService.wanted(c),
   CompanionLink.enabled(c), CodexMessages.enabled(c), allowed
  )
 }

 @Synchronized fun retry(c:Context) {
  val paired=Bridge.paired(c)
  val active=ForegroundConnection.active||BackgroundSyncService.running.value
  val available=paired&&active&&PeerNetworkMonitor.available(c)
  val now=SystemClock.elapsedRealtime()
  when(MoriLink.manualRetry(paired,active,available,lastRetry,now)){
   1->throw BridgeFailure("not_paired","请先连接设备。")
   2->throw BridgeFailure("connection_paused","请回到 Mori 后重试。")
   3->throw BridgeFailure("network_unavailable","恢复 Wi-Fi 或手机热点连接后会自动重连。")
   4->return
  }
  lastRetry=now
  // Wake only retry waits. Starting an already running channel is a no-op.
  DevicePresence.refresh(c);UpdateManager.startWatch(c);CompanionLink.start(c);ReconnectWake.signal()
 }
}
