package dev.mori

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/** Run seed on the previous APK, replace it without clearing data, then run readBack. */
@RunWith(AndroidJUnit4::class)
class UpgradeContinuityTest {
    private val context get() = InstrumentationRegistry.getInstrumentation().targetContext
    private val uri = "mori://pair?host=10.0.2.2&port=42691&pin=" +
        "A9".repeat(32) + "&token=" + "B7".repeat(32)
    private val device = "ac".repeat(32)
    private fun requireDisposableInstall() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("moriUpgradeFixture") == "isolated")
        check(context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0)
        check(android.os.Build.HARDWARE in setOf("ranchu", "goldfish"))
    }

    @Test fun seed() {
        requireDisposableInstall()
        val prefs = context.getSharedPreferences("bridge", 0)
        check(!prefs.contains("pair") && !prefs.contains("devices"))
        check(!File(context.filesDir, "todo").exists())
        check(prefs.edit().putString("pair", Bridge.seal(uri)).commit())
        check(context.getSharedPreferences("appearance", 0).edit().putString("upgradeSample", "深色").commit())
        TodoStore(context, device).update {
            it.patch("upgrade_item", "item", JSONObject().put("title", "保留旧版待办")
                .put("type","task").put("created", 1).put("done", false)
                .put("schedule", JSONObject().put("day", TodayTodo.today()).put("minute", -1)
                    .put("repeat", "once").put("zone", "UTC")), 0)
        }
        ClipboardHistoryStore(context, device).update {
            it.add("跨版本剪贴板", false, 0, System.currentTimeMillis())
        }
        File(context.filesDir, "todo/$device/fixture.jpg").writeBytes(byteArrayOf(1, 4, 9))
        readBack()
    }

    @Test fun readBack() {
        requireDisposableInstall()
        assertEquals(PairConfig.parse(uri), Bridge.config(context))
        assertEquals("深色", context.getSharedPreferences("appearance", 0).getString("upgradeSample", null))
        assertEquals("保留旧版待办", TodoStore(context, device).snapshot().rows
            .single { it.id == "upgrade_item" }.text("title"))
        assertEquals("跨版本剪贴板", ClipboardHistoryStore(context, device).snapshot().rows.single().text)
        assertArrayEquals(byteArrayOf(1, 4, 9), File(context.filesDir, "todo/$device/fixture.jpg").readBytes())
    }

    private val broken get() = File(context.filesDir, "clipboard-history/" + "fe".repeat(32) + ".bin")
    private val blob get() = File(context.filesDir, "todo/$device/files/example.blob")

    private fun waitForStartup() {
        requireDisposableInstall()
        val completed = java.util.concurrent.CountDownLatch(1)
        ProfileUpgrade.whenFinished(context) { completed.countDown() }
        assertTrue(completed.await(20, java.util.concurrent.TimeUnit.SECONDS))
    }

    @Test fun shareWhilePreparingProfile() {
        waitForStartup()
        check(!ProfileUpgrade.blocked && !Bridge.paired(context))
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val screen = UiDevice.getInstance(instrumentation)
        val share = Intent(context, FileTransferActivity::class.java).apply {
            action = Intent.ACTION_SEND
            type = "image/png"
            putExtra(Intent.EXTRA_STREAM, Uri.parse("content://dev.mori.files/example.png"))
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        // Hold the startup gate without depending on device speed, changing
        // production code or writing deliberately corrupt data.
        val field = ProfileUpgrade::class.java.getDeclaredField("work").apply { isAccessible = true }
        val original = field.get(ProfileUpgrade)
        val gate = java.util.concurrent.CompletableFuture<Void>()
        try {
            field.set(ProfileUpgrade, gate)
            assertTrue(instrumentation.startActivitySync(share) is RecoveryActivity)
            gate.complete(null)
            assertTrue(screen.wait(Until.hasObject(By.text("请先连接电脑，再选择要发送的文件")), 8000))
            screen.pressBack()
        } finally {
            gate.complete(null)
            field.set(ProfileUpgrade, original)
        }
    }

    // The legacy task is valid but missing its optional label catalog. A second
    // damaged replica must fail the upgrade after that first write.
    @Test fun prepareFailure() {
        readBack()
        check(!broken.exists())
        val file = MoriReplicaFile(context.filesDir, device, false)
        val legacy = JSONObject(Bridge.unsealBytes(checkNotNull(file.read())))
        legacy.remove("labelCatalog")
        legacy.put("retainedMetadata", "keep me")
        file.write(Bridge.sealBytes(legacy.toString()))
        blob.parentFile!!.mkdirs()
        check(blob.createNewFile())
        blob.writeText("untouched attachment")
        check(broken.createNewFile())
        broken.writeText("invalid-test-replica")
    }

    @Test fun verifyRollbackAndRepairFixture() {
        waitForStartup()
        assertTrue(ProfileUpgrade.blocked)
        readBack()
        val file = MoriReplicaFile(context.filesDir, device, false)
        val value = JSONObject(Bridge.unsealBytes(checkNotNull(file.read())))
        assertFalse(value.has("labelCatalog"))
        assertEquals("keep me", value.getString("retainedMetadata"))
        check(broken.readText() == "invalid-test-replica")
        check(broken.delete())
    }

    @Test fun verifyRetry() {
        waitForStartup()
        assertFalse(ProfileUpgrade.blocked)
        readBack()
        val file = MoriReplicaFile(context.filesDir, device, false)
        val value = JSONObject(Bridge.unsealBytes(checkNotNull(file.read())))
        assertEquals("keep me", value.getString("retainedMetadata"))
        assertEquals(0, value.getJSONArray("labelCatalog").length())
        val saved = File(context.noBackupFilesDir, "mori-upgrade/saved-${UpdateManager.installed(context)}/before")
        assertEquals("untouched attachment", blob.readText())
        assertEquals(blob.readText(), File(saved, "files/todo/$device/files/example.blob").readText())
        assertTrue(File(saved, "shared_prefs/bridge.xml").isFile)
        val checkpoint = File(saved, "files/todo/$device/state.bin").readBytes()
        assertFalse(JSONObject(Bridge.unsealBytes(checkpoint)).has("labelCatalog"))
    }
}
