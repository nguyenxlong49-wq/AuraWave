package dev.aurawave.designsystem

import android.animation.ValueAnimator
import androidx.compose.animation.core.*
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * Canonical brand palette shared with Windows src/styles/tokens.css (v3.0 Liquid Glass Minimal).
 * Keep both files in sync: BgDeep ↔ --color-bg-app, Pearl ↔ --surface-pearl,
 * Mint ↔ --color-accent-primary, Coral ↔ --color-like.
 * Glass alpha levels are platform-tuned: Android fakes frosted glass with gradient
 * sheen + rim (no per-item blur for 120Hz scrolling), so fills run higher than
 * Windows' real backdrop-filter blur.
 */
object MinimalGlassTokens {
    val BgDeep = Color(0xFF090A0D)
    val Pearl = Color(0xFFF5F7FA)
    val Slate = Color(0xB0FFFFFF)
    val Muted = Color(0x6BFFFFFF)
    val Coral = Color(0xFFFF375F)
    val Mint = Color(0xFF6EE7B7)
    val Whisper = Color.White.copy(alpha = 0.06f)
    val Elevated = Color.White.copy(alpha = 0.12f)
    val Active = Color.White.copy(alpha = 0.20f)
    val Border = Color.White.copy(alpha = 0.13f)
    val Specular = Color.White.copy(alpha = 0.28f)
    val Dock = Color(0xAD10121C)
}

@Composable
fun AuraWaveTheme(content: @Composable () -> Unit) {
    val t = MinimalGlassTokens
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = t.Mint,
            secondary = t.Coral,
            background = t.BgDeep,
            surface = t.BgDeep,
            onBackground = t.Pearl,
            onSurface = t.Pearl,
            onSurfaceVariant = t.Slate
        ),
        content = content
    )
}

/**
 * GPU-composited spring press scale modifier for 60/90/120Hz tactile Liquid Glass feel.
 * Runs exclusively via graphicsLayer (no layout pass on frame ticks).
 */
fun Modifier.liquidClickable(
    enabled: Boolean = true,
    pressedScale: Float = 0.965f,
    onClick: () -> Unit
): Modifier = composed {
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val motionEnabled = remember { ValueAnimator.areAnimatorsEnabled() }
    val scale by animateFloatAsState(
        targetValue = if (pressed && motionEnabled) pressedScale else 1f,
        animationSpec = spring(dampingRatio = 0.65f, stiffness = 520f),
        label = "liquidPressScale"
    )
    this
        .graphicsLayer {
            scaleX = scale
            scaleY = scale
        }
        .clickable(
            interactionSource = interactionSource,
            indication = null,
            enabled = enabled,
            onClick = onClick
        )
}

/**
 * Apple Music Liquid Glass surface: diagonal translucent sheen + luminous specular gradient border.
 * Avoids heavy per-item RenderEffect blur inside LazyColumn so 120Hz scrolling stays locked at 0 dropped frames.
 */
@Composable
fun GlassSurface(
    modifier: Modifier = Modifier,
    active: Boolean = false,
    tint: Color? = null,
    cornerRadius: Dp = 20.dp,
    content: @Composable BoxScope.() -> Unit
) {
    val shape = RoundedCornerShape(cornerRadius)
    val topAlpha = if (active) 0.24f else 0.14f
    val midAlpha = if (active) 0.10f else 0.05f
    val botAlpha = if (active) 0.16f else 0.085f

    val bgBrush = Brush.linearGradient(
        0f to Color.White.copy(alpha = topAlpha),
        0.52f to Color.White.copy(alpha = midAlpha),
        1f to Color.White.copy(alpha = botAlpha)
    )
    val rimBrush = Brush.linearGradient(
        0f to Color.White.copy(alpha = if (active) 0.42f else 0.28f),
        0.5f to Color.White.copy(alpha = 0.08f),
        1f to Color.White.copy(alpha = 0.18f)
    )
    Box(
        modifier = modifier
            .clip(shape)
            .then(if (tint != null) Modifier.background(tint.copy(alpha = 0.24f), shape) else Modifier)
            .background(bgBrush, shape)
            .border(1.dp, rimBrush, shape),
        content = content
    )
}

@Composable
fun LiquidDockSurface(
    modifier: Modifier = Modifier,
    cornerRadius: Dp = 24.dp,
    content: @Composable BoxScope.() -> Unit
) {
    val shape = RoundedCornerShape(cornerRadius)
    val sheenBrush = Brush.verticalGradient(
        0f to Color.White.copy(alpha = 0.14f),
        0.42f to Color.White.copy(alpha = 0.02f),
        1f to Color.White.copy(alpha = 0.06f)
    )
    val rimBrush = Brush.verticalGradient(
        0f to Color.White.copy(alpha = 0.34f),
        1f to Color.White.copy(alpha = 0.10f)
    )
    Box(
        modifier = modifier
            .clip(shape)
            .background(MinimalGlassTokens.Dock, shape)
            .background(sheenBrush, shape)
            .border(1.dp, rimBrush, shape),
        content = content
    )
}

/** 120Hz-smooth GPU-composited 3-bar harmonic equalizer for active playing track */
@Composable
fun LiveEqualizerBars(playing: Boolean, modifier: Modifier = Modifier) {
    val motionEnabled = remember { ValueAnimator.areAnimatorsEnabled() }
    val bars = if (playing && motionEnabled) {
        val infinite = rememberInfiniteTransition(label = "eq")
        val p1 by infinite.animateFloat(
            initialValue = 0.35f, targetValue = 1f,
            animationSpec = infiniteRepeatable(tween(420, easing = FastOutSlowInEasing), RepeatMode.Reverse),
            label = "eq1"
        )
        val p2 by infinite.animateFloat(
            initialValue = 0.95f, targetValue = 0.3f,
            animationSpec = infiniteRepeatable(tween(520, easing = FastOutSlowInEasing), RepeatMode.Reverse),
            label = "eq2"
        )
        val p3 by infinite.animateFloat(
            initialValue = 0.45f, targetValue = 0.92f,
            animationSpec = infiniteRepeatable(tween(370, easing = FastOutSlowInEasing), RepeatMode.Reverse),
            label = "eq3"
        )
        listOf(p1, p2, p3)
    } else {
        listOf(0.45f, 0.72f, 0.45f)
    }
    Row(
        modifier.height(14.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.Bottom
    ) {
        bars.forEach { frac ->
            Box(
                Modifier
                    .width(2.5.dp)
                    .fillMaxHeight()
                    .graphicsLayer {
                        scaleY = frac
                        transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 1f)
                    }
                    .background(MinimalGlassTokens.Coral, CircleShape)
            )
        }
    }
}
