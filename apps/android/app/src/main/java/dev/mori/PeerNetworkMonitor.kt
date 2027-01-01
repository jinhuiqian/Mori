package dev.mori

import android.content.Context
import android.content.Intent
import android.net.*
import android.os.Handler
import android.os.Looper
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.NoRouteToHostException
import java.net.Socket
import java.util.concurrent.Executor

internal data class WifiLan(val handle:Long,val fingerprint:String,val subnets:List<HotspotSubnet>)

internal data class PeerLanSnapshot(val wifi:WifiLan?=null,val hotspot:List<HotspotSubnet> = emptyList()) {
 val available get()=wifi!=null||hotspot.isNotEmpty()

 // This follows the same hotspot-first routing choice as socket(). For a
 // direct Wi-Fi peer the Internet gateway and unrelated IPv4 routes can change
 // while the socket remains on the same local link.
 fun path(host:String):PeerLanPath? {
  hotspot.firstOrNull{it.containsPeer(host)}?.let{return PeerLanPath(null,it)}
  val link=wifi?:return null
  val direct=link.subnets.firstOrNull{it.containsPeer(host)}
  return PeerLanPath(link.handle,direct,if(direct==null)link.fingerprint else null)
 }
 fun pathChanged(host:String,updated:PeerLanSnapshot)=available!=updated.available||path(host)!=updated.path(host)
}

internal data class PeerLanPath(val wifiHandle:Long?,val subnet:HotspotSubnet?,val routedFingerprint:String?=null)

// Internet validation and DNS are irrelevant to local sync.
object PeerNetworkMonitor {
 private val handler=Handler(Looper.getMainLooper())
 private var manager:ConnectivityManager?=null
 private var callback:ConnectivityManager.NetworkCallback?=null
 private var unwatchHotspot:(()->Unit)?=null
 private var epoch=0L
 @Volatile private var current:Network?=null
 @Volatile private var tetheredInterfaces=emptySet<String>()
 internal val availability=kotlinx.coroutines.flow.MutableStateFlow(false)
 private var observed=PeerLanSnapshot()
  set(value){field=value;availability.value=value.available}
 private var pending:Runnable?=null
 internal fun fingerprint(p:LinkProperties?):String? {
  p?:return null
  val addresses=p.linkAddresses.filter{it.address is Inet4Address&&!it.address.isLinkLocalAddress&&!it.address.isAnyLocalAddress}.map{it.toString()}.sorted()
  if(addresses.isEmpty())return null
  val routes=p.routes.filter{it.destination.address is Inet4Address}.map{it.toString()}.sorted()
  return "${p.interfaceName}|${addresses.joinToString()}|${routes.joinToString()}"
 }
 internal fun wifi(c:Context):Network? {
  val m=c.getSystemService(ConnectivityManager::class.java)
  fun usable(n:Network)=m.getNetworkCapabilities(n)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)==true&&fingerprint(m.getLinkProperties(n))!=null
  return current?.takeIf{usable(it)}?:m.allNetworks.firstOrNull{usable(it)}
 }
 internal fun hotspots():List<HotspotSubnet> = HotspotNetworks.subnets(tetheredInterfaces)
 internal fun available(c:Context):Boolean = wifi(c)!=null || hotspots().isNotEmpty()
 private fun snapshot(m:ConnectivityManager,n:Network?):PeerLanSnapshot {
  val link=n?.let{network->
   val properties=m.getLinkProperties(network)?:return@let null
   val key=fingerprint(properties)?:return@let null
   val subnets=properties.linkAddresses.mapNotNull{address->
    val ip=address.address as? Inet4Address?:return@mapNotNull null
    HotspotSubnet.from(properties.interfaceName.orEmpty(),ip,address.prefixLength)
   }.sortedBy{it.address.hostAddress}
   WifiLan(network.networkHandle,key,subnets)
  }
  return PeerLanSnapshot(link,hotspots())
 }
 internal fun socket(c:Context,host:String):Socket {
  val lan=wifi(c)
  val subnets=hotspots()
  val downstream=subnets.firstOrNull{it.containsPeer(host)}
  if(downstream!=null){
   val socket=Socket()
   try{
    socket.bind(InetSocketAddress(downstream.address,0))
    return socket
   }catch(error:Exception){socket.close();throw error}
  }
  if(lan!=null)return lan.socketFactory.createSocket()
  if(subnets.isNotEmpty())throw NoRouteToHostException("电脑原地址不在当前热点网段，请重新查找。")
  throw BridgeFailure("WIFI_REQUIRED","请让两端连接同一 Wi-Fi，或让电脑连接手机热点。")
 }
 @Synchronized fun start(c:Context){if(manager!=null)return
  val app=c.applicationContext;val m=c.getSystemService(ConnectivityManager::class.java);manager=m;val ticket=++epoch
  current=wifi(app);observed=snapshot(m,current)
  fun schedule(){handler.post{
   synchronized(this){
    if(ticket!=epoch||pending!=null)return@synchronized
    val next=Runnable{reconcile(app,m,ticket)}
    pending=next
    handler.postDelayed(next,500)
   }
  }}
  val cb=object:ConnectivityManager.NetworkCallback(){
   override fun onAvailable(n:Network)=schedule()
   override fun onLost(n:Network)=schedule()
   override fun onCapabilitiesChanged(n:Network,p:NetworkCapabilities)=schedule()
   override fun onLinkPropertiesChanged(n:Network,p:LinkProperties)=schedule()
  };callback=cb
  try{m.registerNetworkCallback(NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build(),cb);schedule()}catch(_:Exception){callback=null}
  unwatchHotspot=HotspotNetworks.watch(app,Executor{handler.post(it)}){interfaces->
   synchronized(this){
    if(ticket==epoch){
     tetheredInterfaces=interfaces
     schedule()
    }
   }
  }
 }
 @Synchronized fun refresh(c:Context){
  val m=manager?:return
  pending?.let{handler.removeCallbacks(it)}
  reconcile(c.applicationContext,m,epoch)
 }
 @Synchronized private fun reconcile(c:Context,m:ConnectivityManager,ticket:Long){if(ticket!=epoch||manager!=m)return
  pending=null
  val next=wifi(c);val updated=snapshot(m,next);val before=observed
  current=next;observed=updated
  if(updated==before)return
  PeerConnector.lookups.invalidate()
  val enabled=BackgroundSyncService.running.value||ForegroundConnection.active
  val paired=enabled&&Bridge.paired(c)
  val host=if(paired)runCatching{Bridge.config(c).host}.getOrDefault("")else ""
  val action=MoriLink.route(enabled,paired,true,paired&&before.pathChanged(host,updated),updated.available)
  if(action==MoriLink.NO_CHANGE)return
  if(!updated.available)DevicePresence.stop()else DevicePresence.networkChanged(before,updated)
  if(action==MoriLink.PATH_LOST||action==MoriLink.PATH_REPLACED){
   CompanionLink.stop();UpdateManager.stopWatch()
   c.stopService(Intent(c,MirrorService::class.java))
   FileTransferService.networkChanged(updated.available,closeOld=true)
   if(action==MoriLink.PATH_LOST){PeerConnector.wifiLost();Diagnostics.record(c,"NETWORK_LOST");return}
   Diagnostics.record(c,"NETWORK_READY")
  }else if(!before.available && updated.available){
   FileTransferService.networkChanged(available=true,closeOld=false)
  }
  ReconnectWake.signal()
  DevicePresence.start(c);UpdateManager.startWatch(c);CompanionLink.start(c)
 }
 @Synchronized fun stop(){
  epoch++;PeerConnector.lookups.invalidate();pending?.let{handler.removeCallbacks(it)};pending=null
  callback?.let{runCatching{manager?.unregisterNetworkCallback(it)}}
  unwatchHotspot?.let{runCatching{it()}};unwatchHotspot=null;tetheredInterfaces=emptySet()
  callback=null;manager=null;current=null;observed=PeerLanSnapshot()
 }
}
