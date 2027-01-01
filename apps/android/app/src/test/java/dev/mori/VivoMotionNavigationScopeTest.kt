package dev.mori

import android.view.accessibility.AccessibilityNodeInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class VivoMotionNavigationScopeTest {
    private val source = "dev.mori"
    private val manager = VivoMotionNavigationScope.PERMISSION_MANAGER

    @Test fun waitsForSystemPageWithoutScanningOtherApps() {
        val scope = VivoMotionNavigationScope(source)
        assertEquals(VivoMotionNavigationScope.Step.WAIT, scope.observe(source, 100))
        assertEquals(VivoMotionNavigationScope.Step.WAIT, scope.observe(null, 200))
        assertEquals(VivoMotionNavigationScope.Step.SCAN, scope.observe(manager, 500))
        assertEquals(VivoMotionNavigationScope.Step.STOP, scope.observe("com.android.launcher3", 650))
    }

    @Test fun stopsWhenReturningToMoriOrWhenRequestExpires() {
        val scope = VivoMotionNavigationScope(source)
        assertEquals(VivoMotionNavigationScope.Step.SCAN, scope.observe(manager, 450))
        assertEquals(VivoMotionNavigationScope.Step.STOP, scope.observe(source, 550))
        assertEquals(VivoMotionNavigationScope.Step.STOP, scope.observe(manager, 8_000))
    }

    @Test fun acceptsVivosForwardOnlyPermissionsListAndRejectsHorizontalPager() {
        val scope = VivoMotionNavigationScope(source)
        val forward = AccessibilityNodeInfo.ACTION_SCROLL_FORWARD
        assertNull(scope.nextScrollAction("$manager:id/view_pager", setOf(forward)))
        assertEquals(forward, scope.nextScrollAction(VivoMotionNavigationScope.PERMISSIONS_LIST, setOf(forward)))
    }

    @Test fun searchesBackwardsWhenThePermissionsListStartsAtTheBottom() {
        val scope = VivoMotionNavigationScope(source)
        val list = VivoMotionNavigationScope.PERMISSIONS_LIST
        val forward = AccessibilityNodeInfo.ACTION_SCROLL_FORWARD
        val backward = AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD
        assertEquals(backward, scope.nextScrollAction(list, setOf(backward)))
        assertEquals(backward, scope.nextScrollAction(list, setOf(forward, backward)))
        assertNull(scope.nextScrollAction(list, setOf(forward)))
    }
}
