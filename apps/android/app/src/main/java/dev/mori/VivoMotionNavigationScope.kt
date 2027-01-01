package dev.mori

import android.view.accessibility.AccessibilityNodeInfo

internal class VivoMotionNavigationScope(private val sourcePackage: String) {
    private var enteredPermissions = false
    private var scrollDirection = AccessibilityNodeInfo.ACTION_SCROLL_FORWARD

    enum class Step { WAIT, SCAN, STOP }

    fun observe(packageName: String?, elapsedMillis: Long): Step {
        if (elapsedMillis !in 0 until 8_000L) return Step.STOP
        if (packageName == PERMISSION_MANAGER) {
            enteredPermissions = true
            return Step.SCAN
        }
        if (packageName == null || (!enteredPermissions && packageName == sourcePackage)) {
            return Step.WAIT
        }
        return Step.STOP
    }

    fun nextScrollAction(viewId: String?, actions: Set<Int>): Int? {
        if (viewId != PERMISSIONS_LIST) return null
        if (scrollDirection in actions) return scrollDirection
        if (scrollDirection == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD &&
            AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD in actions
        ) {
            scrollDirection = AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD
            return scrollDirection
        }
        return null
    }

    companion object {
        const val PERMISSION_MANAGER = "com.vivo.permissionmanager"
        const val PERMISSIONS_LIST = "$PERMISSION_MANAGER:id/authorize_list"
    }
}
