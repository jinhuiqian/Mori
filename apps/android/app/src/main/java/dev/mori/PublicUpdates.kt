package dev.mori

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.net.URL
import javax.net.ssl.HttpsURLConnection

private const val RELEASES = "https://github.com/jinhuiqian/Mori/releases"
private const val LATEST = "$RELEASES/latest"
private const val FEED = "https://api.github.com/repos/jinhuiqian/Mori/releases?per_page=30"
private const val LIMIT = 2 * 1024 * 1024
private data class ReleaseCheckResult(val status: String, val page: String? = null)

private fun releaseHead(url: String): Pair<Int, String?> {
    val conn = URL(url).openConnection() as HttpsURLConnection
    try {
        conn.requestMethod = "HEAD"
        conn.instanceFollowRedirects = false
        conn.useCaches = false
        conn.connectTimeout = 3000
        conn.readTimeout = 3500
        conn.setRequestProperty("User-Agent", "Mori")
        return conn.responseCode to conn.getHeaderField("Location")
    } finally {
        conn.disconnect()
    }
}

private suspend fun latestRelease(version: String): ReleaseCheckResult? {
    val (code, location) = releaseHead(LATEST)
    if (code !in setOf(301, 302, 303, 307, 308) || location == null) return null
    val reply = JSONObject(MoriUpdates.publicLatest(location, version) ?: return null)
    val next = reply.optString("version")
    if (next.isEmpty()) return ReleaseCheckResult(reply.getString("status"))
    currentCoroutineContext().ensureActive()
    val (asset, target) = releaseHead("$RELEASES/download/v$next/Mori-$next-android.apk")
    if (asset != 200 && !(asset in setOf(301, 302, 303, 307, 308) &&
            target?.startsWith("https://release-assets.githubusercontent.com/") == true)) return null
    return ReleaseCheckResult(reply.getString("status"), reply.getString("page"))
}

private suspend fun checkPublicVersion(version: String): ReleaseCheckResult =
    withContext(Dispatchers.IO) {
        try {
            latestRelease(version)?.let { return@withContext it }
        } catch (_: java.io.IOException) {
            // The browser-facing host can be unavailable while the API still works.
        }
        ensureActive()
        val connection = URL(FEED).openConnection() as HttpsURLConnection
        try {
            connection.apply {
                instanceFollowRedirects = false
                useCaches = false
                connectTimeout = 5000
                readTimeout = 6000
                setRequestProperty("User-Agent", "Mori")
            }
            when (connection.responseCode) {
                200 -> Unit
                404 -> return@withContext ReleaseCheckResult("暂无适用的公开版本")
                403, 429 -> return@withContext ReleaseCheckResult("更新服务暂时受限", LATEST)
                else -> return@withContext ReleaseCheckResult("检查失败，请稍后重试")
            }
            val out = ByteArrayOutputStream()
            connection.inputStream.use { stream ->
                val block = ByteArray(8192)
                while (true) {
                    ensureActive()
                    val count = stream.read(block)
                    if (count < 0) break
                    if (out.size() + count > LIMIT) return@withContext ReleaseCheckResult("版本信息过大，请稍后重试")
                    out.write(block, 0, count)
                }
            }
            val result = MoriUpdates.publicOffer(out.toString("UTF-8"), version)
                ?: return@withContext ReleaseCheckResult("无法读取版本信息")
            val reply = JSONObject(result)
            ReleaseCheckResult(reply.getString("status"), reply.optString("page").takeIf { it.isNotEmpty() })
        } finally {
            connection.disconnect()
        }
    }

// Keep UI and result scoped to this screen. No phone pairing, service or notification required.
@Composable internal fun PublicUpdatesPanel() {
    val context = LocalContext.current
    val version = remember { UpdateManager.version(context) }
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<ReleaseCheckResult?>(null) }
    MoriGroup {
        Column(Modifier.fillMaxWidth().padding(vertical = 16.dp)) {
            Text("Mori", fontWeight = FontWeight.SemiBold, fontSize = 18.sp)
            Text("当前版本 v$version", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
        }
        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        result?.let {
            Text(it.status, Modifier.padding(bottom = 12.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    val page = result?.page
    Button(modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp), enabled = !busy, onClick = {
        if (page != null) {
            runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(page))) }
                .onFailure { result = ReleaseCheckResult("无法打开 GitHub，请检查浏览器") }
        } else if (!busy) {
            busy = true
            result = null
            scope.launch {
                try {
                    result = checkPublicVersion(version)
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    result = ReleaseCheckResult("连接 GitHub 失败，请稍后重试")
                } finally {
                    busy = false
                }
            }
        }
    }) {
        Text(when { busy -> "检查中…" ; page == LATEST -> "查看版本页" ; page != null -> "查看新版" ; else -> "检查更新" })
    }
}
