package dev.mori

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.ui.Modifier

// Run only for changes to stable, composed keys. Compose applies the system
// duration scale, including zero. Scrolling is controlled by LazyColumn.
internal fun LazyItemScope.listPlacement(
    modifier: Modifier = Modifier,
    keepExit: Boolean = true
): Modifier = modifier.animateItem(
    fadeInSpec = tween(120, easing = FastOutSlowInEasing),
    placementSpec = tween(180, delayMillis = if (keepExit) 65 else 0, easing = FastOutSlowInEasing),
    fadeOutSpec = if (keepExit) tween(110, easing = FastOutSlowInEasing) else null
)
