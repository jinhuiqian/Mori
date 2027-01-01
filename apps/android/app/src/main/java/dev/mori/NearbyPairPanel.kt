package dev.mori
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner

internal tailrec fun nearbyOwner(c:Context):LifecycleOwner?=when(c){is LifecycleOwner->c;is ContextWrapper->nearbyOwner(c.baseContext);else->null}
@Composable fun NearbyPairPanel(onPaired:()->Unit){
 val c=LocalContext.current;val state by NearbyConnect.state.collectAsState()
 DisposableEffect(c){val owner=nearbyOwner(c);val observer=LifecycleEventObserver{_,event->if(event==Lifecycle.Event.ON_STOP)NearbyConnect.stop() else if(event==Lifecycle.Event.ON_START)NearbyConnect.start(c)};owner?.lifecycle?.addObserver(observer);NearbyConnect.start(c);onDispose{owner?.lifecycle?.removeObserver(observer);NearbyConnect.stop()}}
 LaunchedEffect(state.phase){if(state.phase=="done")onPaired()}
 when(state.phase){
  "confirm","waiting"->{
   Text(state.name,style=MaterialTheme.typography.titleLarge)
   Text(state.message,style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
   Surface(color=MaterialTheme.colorScheme.surface,shape=MaterialTheme.shapes.medium,modifier=Modifier.fillMaxWidth()){Text(state.comparison,fontFamily=FontFamily.Monospace,fontSize=20.sp,modifier=Modifier.padding(20.dp))}
   if(state.phase=="confirm")Button(onClick={NearbyConnect.confirm()},modifier=Modifier.fillMaxWidth().heightIn(min=50.dp)){Text("一致，连接")}else LinearProgressIndicator(Modifier.fillMaxWidth())
   OutlinedButton(onClick={NearbyConnect.retry(c)},modifier=Modifier.fillMaxWidth().heightIn(min=48.dp)){Text("取消")}
  }
  "connecting"->{Text(state.name,style=MaterialTheme.typography.titleLarge);Text(state.message,color=MaterialTheme.colorScheme.onSurfaceVariant);LinearProgressIndicator(Modifier.fillMaxWidth());TextButton(onClick={NearbyConnect.retry(c)}){Text("取消")}}
  "error"->{Text(state.message,style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant);Button(onClick={NearbyConnect.retry(c)},modifier=Modifier.fillMaxWidth().heightIn(min=50.dp)){Text("重新查找")}}
  else->{
   Text(state.message.ifEmpty{"正在查找附近电脑"},style=MaterialTheme.typography.bodyMedium,color=MaterialTheme.colorScheme.onSurfaceVariant)
   if(state.peers.isEmpty())LinearProgressIndicator(Modifier.fillMaxWidth())else MoriGroup{state.peers.forEachIndexed{index,peer->MoriRow(peer.name){NearbyConnect.choose(c,peer)};if(index<state.peers.lastIndex)MoriLine()}}
  }
 }
}
