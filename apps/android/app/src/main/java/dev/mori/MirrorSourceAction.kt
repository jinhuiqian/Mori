package dev.mori

import android.content.ComponentName
import android.content.Intent
import android.provider.Settings
import android.widget.Toast
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*

/** The computer must reserve this invitation before Android asks to share.
 * After a handoff CompanionActivity owns cancellation of the same request. */
internal suspend fun launchPhoneMirror(
    target: MirrorConsent, current: () -> Boolean, canControl: () -> Boolean,
    reserve: suspend () -> String, cancel: (String) -> Unit,
    launch: (MirrorConsent, String) -> Unit
) {
    currentCoroutineContext().ensureActive()
    if (!current()) throw BridgeFailure("mirror_changed", "连接已变化，请重新发起投屏。")
    val id = reserve()
    var handedOff = false
    try {
        currentCoroutineContext().ensureActive()
        if (!current()) throw BridgeFailure("mirror_changed", "连接已变化，请重新发起投屏。")
        launch(target.restrict(canControl()), id)
        handedOff = true
    } finally {
        if (!handedOff) cancel(id)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun MirrorSourceAction(
    owner: HomeScope, computer: String, available: Boolean, active: Boolean, resume: Boolean,
    sheet: MutableState<Boolean>, idleIcon: @Composable () -> Unit
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var starting by remember(owner) { mutableStateOf<Job?>(null) }
    var changing by remember(owner) { mutableStateOf(false) }
    var control by remember(owner) { mutableStateOf(ComputerAccess.allowed(context, ComputerAccess.CONTROL, owner.peer)) }
    fun access() = MoriAccessibilityService.current != null
    fun canControl() = access() && ComputerAccess.allowed(context, ComputerAccess.CONTROL, owner.peer)
    fun notice(message: String) = Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
    fun begin(withControl: Boolean) {
        if (!owner.current() || starting != null || active || !available) return
        sheet.value = false
        val target = MirrorConsent(owner.peer, owner.generation, withControl && canControl())
        val job = scope.launch(start = CoroutineStart.LAZY) {
            try {
                launchPhoneMirror(
                    target, { owner.current() && !MirrorService.state.value.active }, ::canControl,
                    { CompanionLink.requestMirror(context) },
                    { CompanionLink.cancelMirrorRequest(it, owner.peer) }
                ) { consent, id ->
                    context.startActivity(consent.attach(Intent(context, CompanionActivity::class.java))
                        .putExtra("mirror", true).putExtra("quick", true).putExtra("phoneMirrorRequest", id))
                }
            } catch (_: TimeoutCancellationException) {
                if (owner.current()) notice("电脑未接收投屏，请在电脑端确认后重试。")
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (owner.current()) notice((e as? BridgeFailure)?.message ?: "未能开始投屏，请确认两端保持连接。")
            } finally {
                starting = null
            }
        }
        starting = job
        job.start()
    }
    val pending = starting != null
    val stop = active && !resume
    val title = when {
        pending -> "取消投屏请求"
        stop -> "结束投屏"
        resume -> "恢复投屏"
        else -> "投屏"
    }
    MoriToolbarButton(title, enabled = pending || available, active = active || pending, onClick = {
        when {
            pending -> starting?.cancel()
            !owner.current() -> notice("连接已变化，请重新发起投屏。")
            stop -> MirrorService.stop(context)
            resume -> MirrorService.current?.resumeIntent()?.let(context::startActivity)
            canControl() -> begin(true)
            else -> {
                control = CompanionLink.control(context)
                sheet.value = true
            }
        }
    }) {
        when {
            pending -> CircularProgressIndicator(Modifier.size(19.dp), strokeWidth=2.dp)
            active -> MoriGlyph("cast")
            else -> idleIcon()
        }
    }
    if (!sheet.value || active || pending) return
    val colors = MaterialTheme.colorScheme
    val ready = control && access()
    ModalBottomSheet(onDismissRequest = { sheet.value = false },
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surface, dragHandle = null,
        shape = RoundedCornerShape(topStart=26.dp,topEnd=26.dp)
    ) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(24.dp)) {
            Text("投屏到「"+computer.ifBlank { "当前电脑" }+"」",maxLines=2,
                overflow=TextOverflow.Ellipsis,fontSize=20.sp,fontWeight=FontWeight.SemiBold)
            Spacer(Modifier.height(8.dp))
            Text("共享范围由你在 Android 系统中确认。", fontSize=13.sp,color=colors.onSurfaceVariant)
            Spacer(Modifier.height(20.dp))
            LinkSwitch("允许电脑控制",control,"仅对这台电脑的投屏生效",available && !changing) { value ->
                if (changing || !owner.current()) return@LinkSwitch
                changing = true
                scope.launch {
                    try {
                        if (owner.guarded { CompanionLink.setControl(context.applicationContext, value) }) {
                            if (owner.current()) control = value
                        } else if (owner.current()) notice("未能更改投屏控制权限。")
                    } catch (e: CancellationException) { throw e }
                    catch (_: Exception) { if (owner.current()) notice("权限未保存，请重试。") }
                    finally { changing = false }
                }
            }
            if (control && !ready) {
                OutlinedButton(modifier=Modifier.fillMaxWidth().padding(top=8.dp,bottom=16.dp),
                    enabled=available && !changing, shape=RoundedCornerShape(12.dp), onClick={
                        try {
                            context.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
                                .putExtra(":settings:fragment_args_key",ComponentName(context,MoriAccessibilityService::class.java).flattenToString()))
                        } catch (_: Exception) { notice("无法打开无障碍设置，请在系统设置中开启。") }
                    }) { Text("开启 Mori 无障碍服务") }
            }
            Spacer(Modifier.height(16.dp))
            Button(modifier=Modifier.fillMaxWidth().heightIn(min=48.dp),enabled=available && !changing,
                shape=RoundedCornerShape(12.dp),onClick={begin(ready)},
                colors=ButtonDefaults.buttonColors(containerColor=colors.primaryContainer,contentColor=colors.onPrimaryContainer)
            ) {
                MoriGlyph("cast", Modifier.size(17.dp), colors.onPrimaryContainer)
                Spacer(Modifier.width(8.dp))
                Text(if(ready)"开始投屏与控制" else "仅共享画面")
            }
        }
    }
}
