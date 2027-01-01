package dev.mori

import android.app.Activity
import android.app.AlertDialog
import android.app.AppComponentFactory
import android.app.Application
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.IBinder
import android.widget.ProgressBar
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.util.concurrent.CompletableFuture

// All Mori components use the same process. Run before the upgrade broadcast,
// alarm receiver, widget, transfer service or activity can touch a replica.
class MoriApplication : Application() {
    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(base)
        ProfileUpgrade.start(base)
    }
}

internal object ProfileUpgrade {
    private val peer = Regex("[a-fA-F0-9]{64}")
    @Volatile var problem: String? = null
        private set
    @Volatile private var work: CompletableFuture<Void>? = null
    val blocked get() = work?.let { !it.isDone || it.isCompletedExceptionally } == true || problem != null

    // The common path never schedules a worker. Copying attachments and
    // decrypting large histories on an upgrade must not stall the main thread.
    fun start(c: Context) {
        val version = BuildConfig.VERSION_CODE
        val dir = File(c.dataDir, "no_backup/mori-upgrade")
        if (problem == null && File(dir, "saved-$version").isDirectory && !File(dir, "pending").exists()) {
            prepare(c)
        } else {
            work = CompletableFuture.runAsync { prepare(c) }
        }
    }

    fun whenFinished(c: Context, action: () -> Unit) {
        val task = work
        if (task == null) action()
        else task.whenCompleteAsync({ _, failure ->
            if (failure != null) problem = "资料保护尚未完成。请保留应用和数据后重试。"
            action()
        }, c.mainExecutor)
    }

    private external fun transaction(
        base: String, build: Long, operation: Int, id: String?, sealed: String?
    ): Int

    @Synchronized
    private fun prepare(c: Context) {
        val root = c.dataDir.absolutePath
        val build = BuildConfig.VERSION_CODE.toLong()
        fun step(op: Int, id: String? = null, bytes: String? = null) =
            transaction(root, build, op, id, bytes)
        var pending = false
        problem = try {
            System.loadLibrary("mori_android")
            check(c.noBackupFilesDir.isDirectory)
            when (step(0)) {
                0 -> null
                -2 -> "资料已由更新版本升级。请安装同一签名的更新版本，不要卸载。"
                1 -> {
                    pending = true
                    verify(c) { key, data -> check(step(1, key, data) == 0) }
                    check(step(2) == 0)
                    null
                }
                else -> "升级备份尚未完成。请检查可用空间，保留原应用和资料后重试。"
            }
        } catch (_: Exception) {
            if (pending && step(3) != 0) {
                "恢复尚未完成，已暂停写入。请保留应用和数据，释放存储空间后重试。"
            } else {
                "旧版资料暂时无法验证，已保留原数据。请勿卸载或清除应用数据。"
            }
        } catch (_: UnsatisfiedLinkError) {
            "安装包缺少必要组件。请使用同一签名的完整安装包更新，不要卸载。"
        }
    }

    private fun verify(c: Context, replace: (String, String) -> Unit) {
        val store = c.getSharedPreferences("bridge", Context.MODE_PRIVATE)
        val pair = store.getString("pair", null)
        val devices = store.getString("devices", null)
        val root = c.filesDir
        val tasks = names(root, "todo").filter { peer.matches(it) }
        val history = names(root, "clipboard-history").map { it.substringBefore(".bin") }
            .filter { peer.matches(it) }.distinct()
        // Never create a new keystore key to validate an old encrypted file.
        val hasKey by lazy { KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.containsAlias("mori") }
        fun open(bytes: ByteArray): JSONObject {
            check(hasKey)
            return JSONObject(Bridge.unsealBytes(bytes))
        }
        if (pair != null || devices != null) {
            check(hasKey)
            pair?.let { PairConfig.parse(Bridge.unseal(it)) }
            devices?.let {
                val saved = JSONArray(Bridge.unseal(it))
                for (index in 0 until saved.length()) {
                    val device = saved.getJSONObject(index)
                    check(device.getString("id") == transferPeer(PairConfig.parse(device.getString("uri"))))
                }
            }
        }
        for (id in tasks) {
            val value = MoriReplicaFile(root, id, false).read()?.let { open(it) } ?: continue
            TodoState.read(value).validate()
            // Preserve every original field, including unknown future metadata.
            // A legacy AtomicFile .bak is authoritative until the next normal save.
            if (!value.has("labelCatalog") && !File(root, "todo/$id/state.bin.bak").exists()) {
                value.put("labelCatalog", JSONArray())
                val text = value.toString()
                replace(id, Bridge.seal(text))
                val readBack = checkNotNull(MoriReplicaFile(root, id, false).read())
                check(Bridge.unsealBytes(readBack) == text)
            }
        }
        for (id in history) {
            val bytes = MoriReplicaFile(root, id, true).read() ?: continue
            ClipboardHistoryState.read(open(bytes)).validate()
        }
    }

    private fun names(root: File, name: String): List<String> {
        val dir = File(root, name)
        return if (dir.exists()) checkNotNull(dir.list()).toList() else emptyList()
    }
}

// Keep a failed migration out of the normal startup paths. Retrying never
// opens a blank workspace or dispatches a queued synchronization operation.
class UpgradeComponentFactory : AppComponentFactory() {
    override fun instantiateActivity(loader: ClassLoader, name: String, intent: Intent?): Activity =
        if (!ProfileUpgrade.blocked) super.instantiateActivity(loader, name, intent)
        else RecoveryActivity()

    override fun instantiateReceiver(loader: ClassLoader, name: String, intent: Intent?): BroadcastReceiver =
        if (!ProfileUpgrade.blocked) super.instantiateReceiver(loader, name, intent)
        else object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                if (name != UpgradeReceiver::class.java.name ||
                    intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
                val pending = goAsync()
                ProfileUpgrade.whenFinished(context) {
                    try {
                        if (!ProfileUpgrade.blocked) UpgradeReceiver().onReceive(context, intent)
                    } finally {
                        pending.finish()
                    }
                }
            }
        }

    override fun instantiateService(loader: ClassLoader, name: String, intent: Intent?): Service =
        if (!ProfileUpgrade.blocked) super.instantiateService(loader, name, intent)
        else object : Service() {
            override fun onBind(intent: Intent): IBinder? = null
            override fun onCreate() { super.onCreate(); stopSelf() }
        }
}

internal class RecoveryActivity : Activity() {
    private var originalState: Bundle? = null

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        originalState = saved
        setContentView(android.widget.FrameLayout(this).apply {
            addView(ProgressBar(this@RecoveryActivity).apply { contentDescription = "正在准备本机资料" },
                android.widget.FrameLayout.LayoutParams(-2, -2, android.view.Gravity.CENTER))
        })
        resumeWhenReady()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        // A process restart can arrive with the real activity's state already
        // attached. Don't replace it with the temporary progress view's state.
        originalState?.let(outState::putAll)
    }

    private fun resumeWhenReady() {
        ProfileUpgrade.whenFinished(this) {
            if (isFinishing || isDestroyed) return@whenFinished
            if (ProfileUpgrade.problem != null) showProblem()
            // Android still owns the requested activity record, URI grants and
            // back stack. Let the factory instantiate it now that storage is ready.
            else recreate()
        }
    }
    private fun showProblem() {
        AlertDialog.Builder(this)
            .setTitle("暂时无法打开 Mori")
            .setMessage(ProfileUpgrade.problem)
            .setNegativeButton("关闭") { _, _ -> finish() }
            .setOnCancelListener { finish() }
            .setPositiveButton("重试") { _, _ ->
                ProfileUpgrade.start(applicationContext)
                resumeWhenReady()
            }.show()
    }
}
