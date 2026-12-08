package io.github.patrikthedev.hyperioncapture.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.darkColorScheme

/** Dark Material 3 scheme with a soft rose accent, tuned for a TV viewed from a distance. */
private val Colors = darkColorScheme(
    primary = Color(0xFFF2B8CC),
    onPrimary = Color(0xFF4C1D30),
    primaryContainer = Color(0xFF693246),
    onPrimaryContainer = Color(0xFFFFD9E4),
    secondary = Color(0xFFD9BFC8),
    onSecondary = Color(0xFF3C2A31),
    secondaryContainer = Color(0xFF544048),
    onSecondaryContainer = Color(0xFFF6DBE4),
    tertiary = Color(0xFFF0BB8E),
    background = Color(0xFF120D10),
    onBackground = Color(0xFFEFDFE3),
    surface = Color(0xFF1A1316),
    onSurface = Color(0xFFEFDFE3),
    surfaceVariant = Color(0xFF3A2E33),
    onSurfaceVariant = Color(0xFFD6C2C8),
    border = Color(0xFF9F8C92),
    error = Color(0xFFFFB4AB),
    onError = Color(0xFF690005),
    errorContainer = Color(0xFF93000A),
    onErrorContainer = Color(0xFFFFDAD6),
)

/** Status colours used next to the theme. */
object StatusColors {
    val ok = Color(0xFF9DDBA8)
    val busy = Color(0xFFF0CF8E)
    val off = Color(0xFF9F8C92)
}

@Composable
fun HyperionCaptureTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = Colors, content = content)
}
