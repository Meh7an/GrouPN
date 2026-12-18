package tech.mehran.groupn.ui.theme

import android.app.UiModeManager
import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * The tunnel's own colors, fixed whatever the wallpaper (M4.0): teal for what goes through the
 * VPN, and the route-line colors of the desktop apps.
 */
@Immutable
data class TunnelColors(
    val tunnel: Color,
    val onTunnel: Color,
    val direct: Color,
    val down: Color,
    val downContainer: Color,
    val bypassed: Color,
)

private val LightTunnel = TunnelColors(
    tunnel = Color(0xFF00646E),
    onTunnel = Color(0xFFFFFFFF),
    direct = Color(0xFF646C72),
    down = Color(0xFFB3261E),
    downContainer = Color(0xFFFBECEB),
    bypassed = Color(0xFF8A5300),
)

/** Light high contrast, as DESIGN.md's `tokens.hc.json`: a deeper teal and a darker direct line. */
private val LightContrastTunnel = LightTunnel.copy(tunnel = Color(0xFF004C54), direct = Color(0xFF3C434A))

private val DarkTunnel = TunnelColors(
    tunnel = Color(0xFF7BCDD9),
    onTunnel = Color(0xFF00363C),
    direct = Color(0xFF8B949B),
    down = Color(0xFFFF8F85),
    downContainer = Color(0xFF3A1D1B),
    bypassed = Color(0xFFF0B45A),
)

/** The canvas's sample scheme, for phones without dynamic color (before Android 12). */
private val LightScheme = lightColorScheme(
    primary = Color(0xFF415F91),
    onPrimary = Color(0xFFFFFFFF),
    secondaryContainer = Color(0xFFDAE2F9),
    onSecondaryContainer = Color(0xFF131C2B),
    background = Color(0xFFF9F9FF),
    surface = Color(0xFFF9F9FF),
    onSurface = Color(0xFF191C20),
    onSurfaceVariant = Color(0xFF44474E),
    surfaceContainerLow = Color(0xFFF3F3FA),
    surfaceContainerHigh = Color(0xFFE7E8EE),
    outlineVariant = Color(0xFFC4C6D0),
)

private val DarkScheme = darkColorScheme(
    primary = Color(0xFFAAC7FF),
    onPrimary = Color(0xFF0A305F),
    secondaryContainer = Color(0xFF3E4759),
    onSecondaryContainer = Color(0xFFDAE2F9),
    background = Color(0xFF111318),
    surface = Color(0xFF111318),
    onSurface = Color(0xFFE2E2E9),
    onSurfaceVariant = Color(0xFFC4C6D0),
    surfaceContainerLow = Color(0xFF1D2024),
    surfaceContainerHigh = Color(0xFF282A2F),
    outlineVariant = Color(0xFF44474E),
)

val LocalTunnelColors = staticCompositionLocalOf { LightTunnel }

/** Addresses are set in Roboto Mono, as on the canvas. */
val AddressStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 18.sp, fontWeight = FontWeight.Medium)

private val ExpressiveShapes = Shapes(
    small = RoundedCornerShape(8.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(24.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

private val BoldHeadlines = Typography().let { base ->
    base.copy(
        headlineLarge = base.headlineLarge.copy(fontWeight = FontWeight.SemiBold, fontSize = 32.sp, lineHeight = 40.sp),
        displaySmall = base.displaySmall.copy(fontWeight = FontWeight.SemiBold, fontSize = 36.sp, lineHeight = 44.sp),
    )
}

@Composable
fun GroupnTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val context = LocalContext.current
    val scheme = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && dark -> dynamicDarkColorScheme(context)
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S -> dynamicLightColorScheme(context)
        dark -> DarkScheme
        else -> LightScheme
    }
    val highContrast = Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
        context.getSystemService(UiModeManager::class.java).contrast >= 0.5f
    val tunnel = when {
        dark -> DarkTunnel
        highContrast -> LightContrastTunnel
        else -> LightTunnel
    }
    androidx.compose.runtime.CompositionLocalProvider(LocalTunnelColors provides tunnel) {
        MaterialTheme(colorScheme = scheme, typography = BoldHeadlines, shapes = ExpressiveShapes, content = content)
    }
}
