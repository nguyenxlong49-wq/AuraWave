package dev.aurawave.designsystem

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

object MinimalGlassTokens {
    val BgDeep = Color(0xFF0A0B0E)
    val Pearl = Color(0xFFF5F7FA)
    val Slate = Color(0xFF9AA1AD)
    val Muted = Color(0xFF626976)
    val Mint = Color(0xFF6EE7B7)
    val Whisper = Color.White.copy(alpha = .045f)
    val Elevated = Color.White.copy(alpha = .075f)
    val Active = Color.White.copy(alpha = .14f)
    val Border = Color.White.copy(alpha = .085f)
    val Specular = Color.White.copy(alpha = .16f)
    val Dock = Color(0xA3101217)
}

@Composable
fun AuraWaveTheme(content: @Composable () -> Unit) {
    val t = MinimalGlassTokens
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = t.Mint, background = t.BgDeep, surface = t.BgDeep,
            onBackground = t.Pearl, onSurface = t.Pearl, onSurfaceVariant = t.Slate
        ),
        content = content
    )
}

@Composable
fun GlassSurface(
    modifier: Modifier = Modifier,
    active: Boolean = false,
    cornerRadius: androidx.compose.ui.unit.Dp = 16.dp,
    content: @Composable BoxScope.() -> Unit
) {
    val shape = RoundedCornerShape(cornerRadius)
    Box(
        modifier.background(if (active) MinimalGlassTokens.Active else MinimalGlassTokens.Whisper, shape)
            .border(1.dp, if (active) MinimalGlassTokens.Specular else MinimalGlassTokens.Border, shape),
        content = content
    )
}
