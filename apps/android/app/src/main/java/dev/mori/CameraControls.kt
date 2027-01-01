package dev.mori

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.draw.clipToBounds
import kotlinx.coroutines.delay
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal class CameraFocusCue(val x: Float, val y:Float) {
    var focused by mutableStateOf(false)
}

@Composable
internal fun CameraFocusIndicator(cue:CameraFocusCue, finished:()->Unit) {
    val progress=remember(cue){Animatable(0f)}
    LaunchedEffect(cue){
        progress.animateTo(1f,tween(135,easing=homeCurve))
        delay(510)
        progress.animateTo(2f,tween(170))
        finished()
    }
    Canvas(Modifier.fillMaxSize().clipToBounds()){
        val phase=progress.value
        val edge=(46f + 10f*(1f-phase.coerceAtMost(1f))).dp.toPx()
        val alpha=(2f-phase).coerceIn(0f,1f)
        val origin=Offset(cue.x-edge/2,cue.y-edge/2)
        val frame=Size(edge,edge)
        val radius=CornerRadius(11.dp.toPx())
        val ink=if(cue.focused)Color(0xff52e0a8)else Color.White
        drawRoundRect(Color.Black.copy(alpha=.32f*alpha),origin,frame,radius,style=Stroke(3.dp.toPx()))
        drawRoundRect(ink.copy(alpha=alpha),origin,frame,radius,style=Stroke(1.5.dp.toPx()))
    }
}

/** CameraX and the stock Android controls keep their own accessibility,
 * measurement, focus and ripple implementations. Native code places the rows. */
@Composable
internal fun CameraControls(
    panel: CameraPanel,
    cameraReady: Boolean,
    currentPeer: Boolean,
    destination: String,
    onDone: () -> Unit,
    onRecover: () -> Unit,
    onShoot: () -> Unit,
    preview: @Composable () -> Unit,
    idleHint: String = "",
    retrying: Boolean = false,
    onResend: (() -> Unit)? = null,
) {
    val buttons = remember(panel, cameraReady, currentPeer) { panel.buttons(cameraReady, currentPeer) }
    val error = remember(panel) { panel.error }
    val retryTitle = remember(panel, buttons) { if (error.isEmpty()) "" else panel.retryTitle(buttons) }
    val receipt = remember(panel, buttons, destination) { panel.receipt(buttons, destination) }
    val ready = buttons.ready && !retrying
    val working = buttons.working || retrying
    var slow by remember(working) { mutableStateOf(false) }
    if(working) LaunchedEffect(Unit){delay(185);slow=true}
    val mint = Color(0xff52e0a8)
    CameraLayout(Modifier.fillMaxSize().background(Color(0xff0c0d11)).safeDrawingPadding()) {
        Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onDone, enabled = !working) { Text("完成", color = if(working)Color.Gray else Color.White) }
            Text(destination.ifBlank { "拍照到电脑" }, fontWeight = FontWeight.SemiBold, fontSize = 16.sp,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center, color = Color.White,
                maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Spacer(Modifier.width(64.dp))
        }
        Box(Modifier.fillMaxWidth().background(Color.Black), contentAlignment = Alignment.Center) {
            preview()
            if (error.isNotEmpty()) {
                Column(Modifier.background(Color.Black.copy(alpha=.86f)).padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(error,color = Color.White)
                    TextButton(onClick = onRecover) { Text(retryTitle, color = mint) }
                }
            }
        }
        when {
            onResend != null && !working -> TextButton(onClick = onResend,
                modifier = Modifier.heightIn(min = 48.dp), contentPadding=PaddingValues(horizontal=12.dp)) {
                Text("未送达", color = Color(0xffd4d7df), fontSize = 14.sp)
                Spacer(Modifier.width(10.dp))
                Text("重试发送", color = mint, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
            }
            else -> Text(
                when {
                    retrying -> "正在重试…"
                    idleHint.isNotBlank() -> idleHint
                    else -> receipt
                },
                color = if (buttons.delivered) mint else Color(0xffd4d7df), fontSize = 13.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.heightIn(min=48.dp).wrapContentHeight().padding(horizontal=12.dp))
        }
        Box(Modifier.size(78.dp).clip(CircleShape).background(Color(0xff13151c))
            .border(3.dp, if(ready) Color.White else Color.Gray, CircleShape)
            .semantics { contentDescription = "拍照并发送到" + destination }
            .clickable(enabled = ready, role = Role.Button, onClick = onShoot)
            .padding(7.dp).background(if(ready) Color.White else Color.DarkGray, CircleShape),
            contentAlignment = Alignment.Center) {
            if(slow) CircularProgressIndicator(color = mint, modifier=Modifier.size(28.dp))
        }
        Spacer(Modifier.height(20.dp))
    }
}

@Composable
private fun CameraLayout(modifier: Modifier, content: @Composable () -> Unit) {
    val coordinates = remember { IntArray(6) }
    Layout(content = content, modifier = modifier) { cells, constraints ->
        val width = constraints.maxWidth
        val height = constraints.maxHeight
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val header = cells[0].measure(loose)
        val caption = cells[2].measure(loose.copy(maxHeight = height - header.height))
        val shutter = cells[3].measure(loose.copy(maxHeight = height - header.height - caption.height))
        val foot = cells[4].measure(loose.copy(maxHeight = height - header.height - caption.height - shutter.height))
        check(MoriCamera.layout(
            coordinates, width, height, header.height, caption.width, caption.height,
            shutter.width, shutter.height, foot.height
        ))
        val preview = cells[1].measure(Constraints.fixed(width, coordinates[1]))
        layout(width, height) {
            header.place(0, 0)
            preview.place(0, coordinates[0])
            caption.place(coordinates[2], coordinates[3])
            shutter.place(coordinates[4], coordinates[5])
            foot.place(0, height - foot.height)
        }
    }
}
