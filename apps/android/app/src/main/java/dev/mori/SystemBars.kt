package dev.mori

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.view.Window
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

// Three-button navigation can sit at the side in landscape. Gesture handles
// have an inset but do not reserve a tappable system button area.
internal fun buttonNavigation(window: Window): Boolean {
    val insets = ViewCompat.getRootWindowInsets(window.decorView) ?: return false
    val bar = insets.getInsets(WindowInsetsCompat.Type.navigationBars())
    val taps = insets.getInsets(WindowInsetsCompat.Type.tappableElement())
    return (bar.bottom > 0 && taps.bottom >= bar.bottom) ||
        (bar.left > 0 && taps.left >= bar.left) || (bar.right > 0 && taps.right >= bar.right)
}

internal fun moriDark(context: Context, config: Configuration = context.resources.configuration): Boolean {
    val mode = context.getSharedPreferences("appearance", Context.MODE_PRIVATE)
        .getString("themeMode", "light")
    return mode == "dark" || mode == "system" &&
        (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
}

@Suppress("DEPRECATION")
internal fun applyFlySystemBars(window: Window) {
    val view = window.decorView
    val dark = moriDark(view.context)
    val buttons = buttonNavigation(window)
    val bars = WindowCompat.getInsetsController(window, view)
    window.navigationBarColor = Color.TRANSPARENT
    view.setBackgroundColor(if (dark) Color.rgb(13, 14, 17) else Color.WHITE)
    bars.isAppearanceLightStatusBars = !dark
    // Use the platform contrast layer under light buttons. On some Android 16
    // images dark navigation icons remain white despite the light flag.
    bars.isAppearanceLightNavigationBars = !dark && !buttons
    window.isNavigationBarContrastEnforced = buttons
}
