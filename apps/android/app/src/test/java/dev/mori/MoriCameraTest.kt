package dev.mori

import org.junit.Assert.*
import org.junit.Test

/** Native presentation contract; no image, paired peer or permissions. */
class MoriCameraTest {
    @Test fun focusOnlyFollowsACompletedTap(){
        val tap=CameraTap(12)
        tap.begin(30f,20f)
        assertTrue(tap.end(32f,24f))
        assertFalse(tap.end(32f,24f))
        tap.begin(30f,20f)
        tap.move(90f,80f)
        assertFalse(tap.end(31f,19f))
        tap.begin(30f,20f)
        tap.cancel()
        assertFalse(tap.end(30f,20f))
    }
    @Test fun recoveryAlwaysChecksTheCurrentComputerAndPermission() {
        val missing = CameraPanel().apply(CameraEvent.NoPeer)
        assertEquals("请先在 Mori 中连接电脑", missing.error)
        assertEquals(MoriCamera.OPEN_APP, missing.buttons(false, false).action)
        val denied = missing.apply(CameraEvent.Denied)
        assertEquals("需要相机权限才能拍照", denied.error)
        assertTrue(denied.permissionDenied)
        assertEquals(MoriCamera.OPEN_PERMISSIONS, denied.buttons(false, true).action)
        assertEquals(MoriCamera.OPEN_APP, denied.buttons(false, false).action)
        assertFalse(denied.buttons(true, true).ready)
        assertEquals("打开 Mori",denied.retryTitle(denied.buttons(true,false)))
        assertFalse(CameraPanel().buttons(true,false).ready)
        val granted = denied.apply(CameraEvent.Granted).apply(CameraEvent.Starting)
        assertFalse(granted.permissionDenied)
        assertEquals("", granted.error)
        assertFalse(granted.buttons(false, true).ready)
        assertTrue(granted.buttons(true, true).ready)
        val broken = granted.apply(CameraEvent.Unavailable)
        assertFalse(broken.buttons(true, true).ready)
        assertEquals(MoriCamera.RETRY, broken.buttons(false, true).action)
        val changed = granted.apply(CameraEvent.PeerChanged)
        assertEquals("电脑已切换，请重新打开拍照", changed.error)
        assertFalse(changed.buttons(true, false).ready)
    }

    @Test fun receiptFollowsTheTransferInsteadOfTheShutter() {
        val busy = CameraPanel().apply(CameraEvent.Shutter)
        assertTrue(busy.working)
        assertFalse(busy.buttons(true, true).ready)
        fun caption(value: CameraPanel) = value.receipt(value.buttons(true, true), "演示电脑")
        assertEquals("正在拍照…", caption(busy))
        val queued = busy.apply(CameraEvent.Enqueued)
        assertFalse(queued.working)
        assertEquals("已加入发送队列", caption(queued))
        for ((status, text) in listOf(
            "queued" to "已加入发送队列",
            "sending" to "正在发送…",
            "sent" to "已送达 演示电脑",
            "paused" to "等待电脑连接 · 将自动续传",
            "failed" to "未送达，请到发送记录重试",
            "cancelled" to "发送已取消"
        )) {
            val panel = queued.apply(CameraEvent.transfer(status))
            assertEquals(text, caption(panel))
            assertEquals(status == "sent", panel.buttons(true, true).delivered)
        }
    }

    @Test fun activePeerOnlySuppliesIdleHintAndAStaleReceiptCannotSaySent() {
        val peer = PeerLink("laptop", 3L, false, "WIFI_REQUIRED")
        assertEquals("等待 Wi-Fi，照片将暂存", peer.cameraHint("laptop", 3L))
        assertEquals("", peer.cameraHint("other", 3L))
        assertEquals("", peer.cameraHint("laptop", 4L))
        assertEquals("", peer.copy(connected = true).cameraHint("laptop", 3L))
        assertEquals("", peer.copy(error = "").cameraHint("laptop", 3L))
        for (event in listOf(CameraEvent.OriginalGone, CameraEvent.Removed, CameraEvent.Unknown)) {
            val panel = CameraPanel().apply(CameraEvent.Delivered).apply(event)
            val buttons = panel.buttons(true, true)
            assertTrue(buttons.ready)
            assertFalse(buttons.delivered)
            assertFalse(panel.receipt(buttons, "电脑").contains("已送达"))
        }
    }

    @Test fun failedCaptureAndRetainedCopyHaveDistinctRecovery() {
        val busy=CameraPanel().apply(CameraEvent.Shutter)
        for ((event, message) in listOf(
            CameraEvent.NotReady to "相机尚未就绪，请重试",
            CameraEvent.CaptureFailed to "拍摄未完成，请重试",
            CameraEvent.Retained to "照片已保留，打开 Mori 继续发送",
            CameraEvent.RetryRequired to "照片已保留，请到发送记录重试",
            CameraEvent.Switched to "电脑已切换，照片未发送",
            CameraEvent.SaveFailed to "未能保存照片，请检查手机空间"
        )) {
            val state = busy.apply(event)
            val buttons = state.buttons(true, true)
            assertTrue(buttons.ready)
            assertFalse(buttons.working)
            assertFalse(buttons.delivered)
            assertEquals(message, state.receipt(buttons, "演示电脑"))
        }
    }
}
