package dev.mori

import android.app.KeyguardManager
import android.content.Intent
import android.os.Bundle
import android.text.format.DateFormat
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.lang.ref.WeakReference
import java.util.Date

class TodoAlarmActivity : ComponentActivity() {
    private var token by mutableStateOf<String?>(null)
    private var locked by mutableStateOf(true)
    private val keyguard get() = getSystemService(KeyguardManager::class.java)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setShowWhenLocked(true)
        setTurnScreenOn(true)
        enableEdgeToEdge()
        token = intent.identifier
        setContent {
            val active by TodoReminders.ringing.collectAsState()
            val alarm = active?.takeIf { it.event.token == token }
            if (alarm == null) {
                LaunchedEffect(token) { finish() }
            } else key(alarm.event.token) {
                MoriTheme { AlarmContent(alarm) }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        token = intent.identifier
        locked = keyguard.isDeviceLocked
    }

    override fun onResume() {
        super.onResume()
        locked = keyguard.isDeviceLocked
        TodoReminders.foreground = WeakReference(this)
        applyFlySystemBars(window)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        locked = keyguard.isDeviceLocked
        if (hasFocus) applyFlySystemBars(window)
    }

    override fun onPause() {
        if (TodoReminders.foreground?.get() === this) TodoReminders.foreground = null
        locked = true
        super.onPause()
    }

    private fun openTodo(event: TodoAlarmEvent) {
        if (keyguard.isDeviceLocked) {
            keyguard.requestDismissKeyguard(this, object : KeyguardManager.KeyguardDismissCallback() {
                override fun onDismissSucceeded() {
                    if (!isFinishing && !isDestroyed && !keyguard.isDeviceLocked) openTodo(event)
                }
            })
            return
        }
        if (TodoReminders.ringing.value?.event == event) {
            startActivity(event.workspace(this))
            finish()
        }
    }

    @Composable
    private fun AlarmContent(alarm: TodoAlarmDisplay) {
        var busy by remember { mutableStateOf(false) }
        var failed by remember { mutableStateOf(false) }
        val scope = rememberCoroutineScope()
        val event = alarm.event
        fun resolve(action: String) {
            if (busy || (action == "complete" && keyguard.isDeviceLocked)) return
            busy = true
            scope.launch {
                val resolved = withContext(Dispatchers.IO) {
                    TodoReminders.ringing.value?.event == event &&
                        TodoReminders.action(this@TodoAlarmActivity, event.peer, event.key, action, event)
                }
                if (resolved) finish() else {
                    failed = true
                    busy = false
                }
            }
        }

        val open = { if (!busy) openTodo(event) }
        val details: @Composable () -> Unit = {
            AlarmDetails(alarm, locked, busy, open)
        }
        val actions: @Composable () -> Unit = {
            AlarmActions(alarm.checklist, locked, busy, failed, open, ::resolve)
        }
        Box(Modifier.fillMaxSize().safeDrawingPadding(), contentAlignment = Alignment.Center) {
            BoxWithConstraints(Modifier.widthIn(max = 840.dp).fillMaxSize()) {
                if (maxWidth >= 580.dp && maxWidth > maxHeight) {
                    Row(
                        Modifier.fillMaxSize().padding(horizontal = 28.dp, vertical = 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(32.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) { details() }
                        Column(Modifier.weight(.85f).verticalScroll(rememberScrollState())) { actions() }
                    }
                } else {
                    Column(
                        Modifier.align(Alignment.Center).widthIn(max = 460.dp).fillMaxSize()
                            .padding(horizontal = 24.dp, vertical = 16.dp),
                        verticalArrangement = Arrangement.spacedBy(22.dp)
                    ) {
                        Column(
                            Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()),
                            verticalArrangement = Arrangement.Center
                        ) { details() }
                        Column(Modifier.heightIn(max = this@BoxWithConstraints.maxHeight * .55f).verticalScroll(rememberScrollState())) {
                            actions()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AlarmDetails(alarm: TodoAlarmDisplay, locked: Boolean, busy: Boolean, open: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val clock = DateFormat.getTimeFormat(LocalContext.current).format(Date(alarm.at))
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
        Image(painterResource(R.drawable.mori_logo), null, Modifier.size(28.dp))
        Spacer(Modifier.width(10.dp))
        Text("待办提醒", Modifier.weight(1f), color = colors.onSurfaceVariant, style = MaterialTheme.typography.titleMedium)
        if (!locked && !alarm.checklist) TextButton(enabled = !busy, onClick = open) { Text("打开待办") }
    }
    Spacer(Modifier.height(20.dp))
    Text(clock, fontSize = 46.sp, lineHeight = 56.sp, fontWeight = FontWeight.Medium, color = colors.primary)
    Spacer(Modifier.height(8.dp))
    if (locked) {
        Text("解锁后查看待办", style = MaterialTheme.typography.titleLarge)
        return
    }
    Text(alarm.title, fontSize = 27.sp, lineHeight = 37.sp, fontWeight = FontWeight.SemiBold)
    if (alarm.detail.isNotEmpty()) {
        Spacer(Modifier.height(10.dp))
        Text(alarm.detail, color = colors.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge)
    }
    if (alarm.remaining > 0) {
        Spacer(Modifier.height(16.dp))
        Text("还有 " + alarm.remaining + " 条提醒", color = colors.onSurfaceVariant,
            style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
private fun AlarmActions(
    checklist: Boolean,
    locked: Boolean,
    busy: Boolean,
    failed: Boolean,
    open: () -> Unit,
    resolve: (String) -> Unit
) {
    val colors = MaterialTheme.colorScheme
    val button = Modifier.fillMaxWidth().heightIn(min = 54.dp)
    val shape = MaterialTheme.shapes.medium
    val label = MaterialTheme.typography.titleMedium
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (failed) Text("提醒已变化，请打开待办查看", color = colors.error)
        Button(
            onClick = { if (checklist || locked) open() else resolve("complete") },
            modifier = button, enabled = !busy, shape = shape
        ) {
            Text(when { locked -> "解锁查看"; checklist -> "打开清单"; else -> "完成" }, style = label)
        }
        FilledTonalButton(
            onClick = { resolve("snooze") }, modifier = button, enabled = !busy, shape = shape,
            colors = ButtonDefaults.filledTonalButtonColors(contentColor = colors.primary)
        ) { Text("10 分钟后再提醒", style = label) }
        TextButton(
            onClick = { resolve("dismiss") }, modifier = button, enabled = !busy, shape = shape,
            colors = ButtonDefaults.textButtonColors(contentColor = colors.onSurfaceVariant)
        ) { Text("停止本次提醒", style = label) }
    }
}
