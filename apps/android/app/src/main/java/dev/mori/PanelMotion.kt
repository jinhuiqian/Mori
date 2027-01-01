package dev.mori

import android.animation.ValueAnimator
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer

/** A small amount of contrast settles over the system dimmer. No layout
 * movement while the IME opens, and no retained layer once settled. */
@Composable internal fun Modifier.panelArrival(): Modifier {
    var settled by remember { mutableStateOf(!ValueAnimator.areAnimatorsEnabled()) }
    if (settled) return this
    val ink = remember { Animatable(.82f) }
    LaunchedEffect(Unit) {
        ink.animateTo(1f, tween(130, easing = FastOutSlowInEasing))
        settled = true
    }
    return graphicsLayer { alpha = ink.value }
}
