package dev.mori

import androidx.compose.foundation.background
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

import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.Density
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.*
import org.junit.Assert.*
import org.junit.runner.RunWith

// Isolated fixture, no camera permission, peer identity, live image or network.
@RunWith(AndroidJUnit4::class)
class CameraParityFixture {
    @get:Rule val ui = createComposeRule()
    private data class Scene(
        val panel:CameraPanel,
        val ready:Boolean,
        val name:String="演示电脑",
        val receipt:String="",
        val error:String="",
        val retryTitle:String="",
        val landscape:Boolean=false,
        val scale:Float=1f,
    )
    private val cases=listOf(
        Scene(CameraPanel(),true),
        Scene(CameraPanel().apply(CameraEvent.NoPeer),false,"","","请先在 Mori 中连接电脑","打开 Mori"),
        Scene(CameraPanel().apply(CameraEvent.Denied),false,error="需要相机权限才能拍照",retryTitle="打开权限设置"),
        Scene(CameraPanel().apply(CameraEvent.Unavailable),false,error="无法打开相机，请检查权限或其他相机应用",retryTitle="重试",landscape=true),
        Scene(CameraPanel().apply(CameraEvent.Delivered),true,receipt="已送达 演示电脑"),
        Scene(CameraPanel().apply(CameraEvent.Paused),true,receipt="等待电脑连接 · 将自动续传",landscape=true,scale=1.25f),
        Scene(CameraPanel().apply(CameraEvent.Retained),true,receipt="照片已保留，打开 Mori 继续发送",scale=1.5f),
    )
    @Test fun retryUsesTheReceiptSpaceAndNeverTakesAnotherPhoto() {
        var retries = 0
        var working by mutableStateOf(false)
        ui.setContent {
            MoriTheme {
                CameraControls(CameraPanel().apply(CameraEvent.Failed), true, true, "演示电脑",
                    {}, {}, { fail("resend triggered shutter") },
                    { Box(Modifier.fillMaxSize().background(Color(0xff24364b))) },
                    retrying = working, onResend = { retries++; working = true })
            }
        }
        ui.onNodeWithText("重试发送").performClick()
        ui.onNodeWithText("重试发送").assertDoesNotExist()
        ui.onNodeWithContentDescription("拍照并发送到演示电脑").assertIsNotEnabled()
        ui.onNodeWithText("完成").assertIsNotEnabled()
        ui.runOnIdle { assertEquals(1, retries) }
    }
    @Test fun compareStaticScreensAndActions() {
        var candidate by mutableStateOf(false)
        var state by mutableStateOf(cases.first())
        var shots=0
        var retries=0
        var closes=0
        val preview:@Composable ()->Unit = {Box(Modifier.fillMaxSize().background(Color(0xff24364b)))}
        ui.setContent {
          val v=state
          MoriTheme {
            BoxWithConstraints(Modifier.fillMaxSize()) {
                val w=if(v.landscape)740 else 390
                val h=if(v.landscape)390 else 740
                val d=minOf(constraints.maxWidth.toFloat()/w,constraints.maxHeight.toFloat()/h)
                CompositionLocalProvider(LocalDensity provides Density(d,v.scale)) {
                   Box(Modifier.requiredSize(w.dp,h.dp).testTag("cameraWindow")) {
                     if(candidate) CameraControls(v.panel,v.ready,v.name.isNotEmpty(),v.name,{closes++},{retries++},{shots++},preview)
                     else original(v.name,v.ready,false,v.error,v.retryTitle,v.receipt,{},{},{},preview)
                   }
                }
            }
          }
        }
        fun frame()=ui.onNodeWithTag("cameraWindow").captureToImage().asAndroidBitmap()
        val mismatches=mutableListOf<String>()
        cases.forEachIndexed { index,v->
            ui.runOnIdle{state=v;candidate=false}
            ui.waitForIdle()
            val a=frame()
            ui.runOnIdle{candidate=true}
            ui.waitForIdle()
            val b=frame()
            if(!a.sameAs(b)){
                val pixels=IntArray(a.width*a.height)
                val changed=IntArray(b.width*b.height)
                a.getPixels(pixels,0,a.width,0,0,a.width,a.height)
                b.getPixels(changed,0,b.width,0,0,b.width,b.height)
                val diff=pixels.indices.count{pixels[it]!=changed[it]}
                val first=pixels.indices.firstOrNull{pixels[it]!=changed[it]}
                mismatches.add("scene $index changed $diff of "+pixels.size+" first="+first?.let{Pair(it%a.width,it/a.width)})
            }
            if(v.ready)ui.onNodeWithContentDescription("拍照并发送到"+v.name).assertIsEnabled()
            else ui.onNodeWithContentDescription("拍照并发送到"+v.name).assertIsNotEnabled()
        }
        ui.runOnIdle{state=cases[2]};ui.onNodeWithText("打开权限设置").performClick()
        ui.runOnIdle{state=cases.first()};ui.onNodeWithContentDescription("拍照并发送到演示电脑").performClick()
        ui.runOnIdle{state=Scene(CameraPanel().apply(CameraEvent.Shutter),false)}
        ui.onNodeWithContentDescription("拍照并发送到演示电脑").assertIsNotEnabled()
        ui.onNodeWithText("完成").assertIsNotEnabled()
        ui.runOnIdle{state=cases.first()};ui.onNodeWithText("完成").performClick()
        ui.runOnIdle{assertEquals(1,shots);assertEquals(1,retries);assertEquals(1,closes)}
        assertTrue(mismatches.joinToString(),mismatches.isEmpty())
    }
}
@Composable
private fun original(
    destination:String,ready:Boolean,working:Boolean,error:String,retryTitle:String,receipt:String,
    onDone:()->Unit,onRecover:()->Unit,onShoot:()->Unit,preview:@Composable ()->Unit
){
    val mint=Color(0xff52e0a8)
    Column(
        Modifier.fillMaxSize().background(Color(0xff0c0d11)).safeDrawingPadding(),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onDone, enabled = !working) { Text("完成", color = Color.White) }
            Text(destination.ifBlank { "拍照到电脑" }, fontWeight = FontWeight.SemiBold, fontSize = 16.sp,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center, color = Color.White,
                maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            Spacer(Modifier.width(64.dp))
        }
        Box(Modifier.fillMaxWidth().weight(1f).background(Color.Black), contentAlignment = Alignment.Center) {
            preview()
            if (error.isNotEmpty()) {
                Column(Modifier.background(Color.Black.copy(alpha=.86f)).padding(24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(error,color = Color.White)
                    TextButton(onClick = onRecover) { Text(retryTitle, color = mint) }
                }
            }
        }
        Text(receipt.ifBlank { "拍下即发送" }, color = if (receipt.startsWith("已送达")) mint else Color(0xffd4d7df),
            fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal=12.dp, vertical=12.dp))
        Box(Modifier.size(78.dp).clip(CircleShape).background(Color(0xff13151c))
            .border(3.dp, if(ready) Color.White else Color.Gray, CircleShape)
            .semantics { contentDescription = "拍照并发送到" + destination }
            .clickable(enabled = ready, role = Role.Button, onClick = onShoot)
            .padding(7.dp).background(if(ready) Color.White else Color.DarkGray, CircleShape),
            contentAlignment = Alignment.Center) {
            if(working) CircularProgressIndicator(color = mint, modifier=Modifier.size(28.dp))
        }
        Spacer(Modifier.height(20.dp))
    }
}
