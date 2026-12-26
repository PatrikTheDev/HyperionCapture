package io.github.patrikthedev.hyperioncapture.ui

import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.automirrored.rounded.Input
import androidx.compose.material.icons.rounded.LowPriority
import androidx.compose.material.icons.rounded.PhotoSizeSelectLarge
import androidx.compose.material.icons.rounded.PowerSettingsNew
import androidx.compose.material.icons.rounded.RestartAlt
import androidx.compose.material.icons.rounded.RocketLaunch
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.tv.material3.Border
import androidx.tv.material3.Button
import androidx.tv.material3.ClickableSurfaceDefaults
import androidx.tv.material3.Icon
import androidx.tv.material3.LocalContentColor
import androidx.tv.material3.MaterialTheme
import androidx.tv.material3.OutlinedButton
import androidx.tv.material3.Surface
import androidx.tv.material3.SurfaceDefaults
import androidx.tv.material3.Switch
import androidx.tv.material3.SwitchDefaults
import androidx.tv.material3.Text
import io.github.patrikthedev.hyperioncapture.AgentConfig
import io.github.patrikthedev.hyperioncapture.AgentSupervisor
import io.github.patrikthedev.hyperioncapture.AgentSupervisor.AgentState
import kotlinx.coroutines.delay

private val FPS_STEPS = listOf(10, 15, 20, 24, 30, 40, 50, 60)
private val HEIGHT_STEPS = listOf(72, 90, 108, 135, 180, 270, 360, 540)
private val PRIORITY_STEPS = (100..190 step 10).toList()

private data class CaptureMode(val id: String, val title: String, val detail: String)

private val CAPTURE_MODES = listOf(
    CaptureMode("auto", "Automatic", "Input signal with HDR detection; TV picture for menus and apps"),
    CaptureMode("source", "Input signal", "SDR, HDR10 and Dolby Vision decoded here, 30 fps"),
    CaptureMode("ps5", "PS5", "Fast, corrected lighting on HDMI 3 with BT.2020 RGB, automatic elsewhere"),
    CaptureMode("output", "TV picture", "The panel image at 60 fps; dim with HDR input"),
)

@Composable
fun MainScreen() {
    val context = LocalContext.current
    var config by remember { mutableStateOf(AgentConfig.load(context)) }
    var status by remember { mutableStateOf(AgentSupervisor.status) }
    var editingServer by remember { mutableStateOf(false) }

    // Follow changes made elsewhere, e.g. `am start` extras.
    DisposableEffect(context) {
        val prefs = AgentConfig.prefs(context)
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
            config = AgentConfig.load(context)
        }
        prefs.registerOnSharedPreferenceChangeListener(listener)
        onDispose { prefs.unregisterOnSharedPreferenceChangeListener(listener) }
    }
    LaunchedEffect(Unit) {
        while (true) {
            status = AgentSupervisor.status
            delay(1_000)
        }
    }
    // Settle slider changes before restarting the agent.
    LaunchedEffect(config) {
        delay(700)
        AgentSupervisor.poke()
    }
    fun update(transform: (AgentConfig) -> AgentConfig) {
        config = transform(config).also { it.save(context) }
    }

    Box(
        Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.background)
            .background(
                Brush.radialGradient(
                    colors = listOf(Color(0xFF5A2A3E).copy(alpha = 0.55f), Color.Transparent),
                    center = Offset(0f, 0f),
                    radius = 1400f,
                ),
            )
            .background(
                Brush.radialGradient(
                    colors = listOf(Color(0xFF3B2A55).copy(alpha = 0.45f), Color.Transparent),
                    center = Offset(2600f, 2000f),
                    radius = 1600f,
                ),
            ),
    ) {
        CompositionLocalProvider(LocalContentColor provides MaterialTheme.colorScheme.onBackground) {
        Row(Modifier.fillMaxSize().padding(horizontal = 48.dp, vertical = 32.dp)) {
            StatusPane(config, status, Modifier.weight(0.42f).fillMaxHeight())
            Spacer(Modifier.width(32.dp))
            SettingsList(
                config = config,
                context = context,
                onUpdate = ::update,
                onEditServer = { editingServer = true },
                modifier = Modifier.weight(0.58f).fillMaxHeight(),
            )
        }
        }
    }

    if (editingServer) {
        ServerDialog(
            config = config,
            onDismiss = { editingServer = false },
            onSave = { host, port ->
                update { it.copy(host = host, flatbufferPort = port) }
                editingServer = false
            },
        )
    }
}

@Composable
private fun StatusPane(config: AgentConfig, status: AgentSupervisor.Status, modifier: Modifier) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Text("Hyperion Capture", style = MaterialTheme.typography.displaySmall)
        Text(
            "Ambient lighting from everything on screen",
            style = MaterialTheme.typography.bodyLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(4.dp))

        val (headline, dot) = headline(config, status)
        Panel {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(12.dp).background(dot, CircleShape))
                Spacer(Modifier.width(12.dp))
                Text(headline, style = MaterialTheme.typography.titleLarge, maxLines = 2)
            }
            Spacer(Modifier.height(16.dp))
            InfoLine("Source", sourceLabel(status))
            InfoLine("Sending to", if (config.host.isBlank()) "Not set" else "${config.host}:${config.flatbufferPort}")
            InfoLine("Picture", "${config.fps} fps · ${widthFor(config.outputHeight)} × ${config.outputHeight}")
            InfoLine("Device link", if (status.adbConnected) "Connected" else status.adb)
        }

        if (status.logTail.isNotBlank()) {
            Panel(Modifier.weight(1f, fill = false)) {
                Text(
                    "Agent log",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(8.dp))
                Text(
                    status.logTail.lines().takeLast(5).joinToString("\n") { logLine(it) },
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 10,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun Panel(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Surface(
        modifier = modifier.fillMaxWidth(),
        shape = RoundedCornerShape(24.dp),
        colors = SurfaceDefaults.colors(
            containerColor = MaterialTheme.colorScheme.surface.copy(alpha = 0.72f),
            contentColor = MaterialTheme.colorScheme.onSurface,
        ),
        border = Border(BorderStroke(1.dp, MaterialTheme.colorScheme.surfaceVariant)),
    ) {
        Column(Modifier.padding(20.dp)) { content() }
    }
}

@Composable
private fun InfoLine(label: String, value: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = 3.dp)) {
        Text(
            label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.width(96.dp),
        )
        Text(value, style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

private fun headline(config: AgentConfig, status: AgentSupervisor.Status): Pair<String, Color> = when {
    !config.enabled -> "Capture is off" to StatusColors.off
    config.validationError() != null -> (config.validationError() ?: "") to StatusColors.busy
    !status.adbConnected -> "Connecting to the TV's adb" to StatusColors.busy
    status.publishFailing -> "Can't reach ${config.host}" to MaterialThemeError
    status.origin == "capture refused (HAL 31)" -> "TV refused capture (HAL 31)" to StatusColors.busy
    status.agentState == AgentState.Running -> "Streaming to Hyperion" to StatusColors.ok
    else -> "Starting the capture agent" to StatusColors.busy
}

private val MaterialThemeError = Color(0xFFFFB4AB)

/** "2026-…Z  INFO hyperion_capture::pipeline: message" → "INFO message". */
private fun logLine(line: String): String {
    val rest = line.substringAfter("Z ").trim()
    val level = rest.substringBefore(' ')
    val message = rest.substringAfter(' ').trim().let { msg ->
        if (msg.startsWith("hyperion_capture")) msg.substringAfter(": ") else msg
    }
    return "$level $message"
}

private fun sourceLabel(status: AgentSupervisor.Status): String = when (status.origin) {
    null -> "Waiting for the first frame"
    "output point, HDMI 3 compensated" -> "PS5 · HDMI 3"
    "output point" -> "TV picture"
    "source point, SDR" -> "Input signal · SDR"
    "source point, Dolby Vision" -> "Input signal · Dolby Vision"
    "source point, HDR10" -> "Input signal · HDR10"
    "capture refused (HAL 31)" -> "No frames · check the TV input"
    else -> status.origin.replaceFirstChar { it.uppercase() }
}

/** Mirrors the agent: 16:9 width rounded to a multiple of 16. */
private fun widthFor(height: Int): Int = ((height * 16 / 9.0 / 16).let { Math.round(it) } * 16).toInt()

@Composable
private fun SettingsList(
    config: AgentConfig,
    context: Context,
    onUpdate: ((AgentConfig) -> AgentConfig) -> Unit,
    onEditServer: () -> Unit,
    modifier: Modifier,
) {
    val first = remember { FocusRequester() }
    LaunchedEffect(Unit) { first.requestFocus() }
    val mode = CAPTURE_MODES.firstOrNull { it.id == config.capturePoint } ?: CAPTURE_MODES.first()

    LazyColumn(
        modifier = modifier,
        contentPadding = PaddingValues(vertical = 24.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        item {
            SettingRow(
                icon = Icons.Rounded.PowerSettingsNew,
                title = "Capture",
                value = if (config.enabled) "On" else "Off",
                modifier = Modifier.focusRequester(first),
                onClick = { onUpdate { it.copy(enabled = !it.enabled) } },
                trailing = {
                    Switch(
                        checked = config.enabled,
                        onCheckedChange = null,
                        colors = SwitchDefaults.colors(
                            checkedThumbColor = MaterialTheme.colorScheme.onPrimary,
                            checkedTrackColor = MaterialTheme.colorScheme.primary,
                        ),
                    )
                },
            )
        }
        item {
            SettingRow(
                icon = Icons.Rounded.Dns,
                title = "Hyperion server",
                value = if (config.host.isBlank()) "Not set" else "${config.host}:${config.flatbufferPort}",
                onClick = onEditServer,
            )
        }
        item {
            val index = CAPTURE_MODES.indexOf(mode)
            fun select(i: Int) = onUpdate { it.copy(capturePoint = CAPTURE_MODES[i].id) }
            SettingRow(
                icon = Icons.AutoMirrored.Rounded.Input,
                title = "Capture source",
                value = "${mode.title} · ${mode.detail}",
                onClick = { select((index + 1) % CAPTURE_MODES.size) },
                onStep = { delta -> select((index + delta).coerceIn(0, CAPTURE_MODES.lastIndex)) },
                below = { Segments(CAPTURE_MODES.map { it.title }, index) },
            )
        }
        item {
            SteppedRow(
                icon = Icons.Rounded.Speed,
                title = "Frame rate",
                steps = FPS_STEPS,
                current = config.fps,
                label = { "$it fps" },
                onSelect = { value -> onUpdate { it.copy(fps = value) } },
            )
        }
        item {
            SteppedRow(
                icon = Icons.Rounded.PhotoSizeSelectLarge,
                title = "Resolution",
                steps = HEIGHT_STEPS,
                current = config.outputHeight,
                label = { "${widthFor(it)} × $it" },
                onSelect = { value -> onUpdate { it.copy(outputHeight = value) } },
            )
        }
        item {
            SteppedRow(
                icon = Icons.Rounded.LowPriority,
                title = "Priority",
                steps = PRIORITY_STEPS,
                current = config.priority,
                label = { "$it · lower wins" },
                onSelect = { value -> onUpdate { it.copy(priority = value) } },
            )
        }
        item {
            SettingRow(
                icon = Icons.Rounded.RestartAlt,
                title = "Restart capture agent",
                value = "Stops the agent and starts it again with the current settings",
                onClick = { AgentSupervisor.restart() },
            )
        }
        item {
            SettingRow(
                icon = Icons.Rounded.RocketLaunch,
                title = "Start at boot",
                value = bootStatus(context),
                onClick = {},
            )
        }
    }
}

/** A settings row with a round icon, a title and value, an optional trailing control
 * and optional content underneath. Left/right call [onStep] while the row is focused. */
@Composable
private fun SettingRow(
    icon: ImageVector,
    title: String,
    value: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    onStep: ((Int) -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
    below: (@Composable () -> Unit)? = null,
) {
    var focused by remember { mutableStateOf(false) }
    Surface(
        onClick = onClick,
        modifier = modifier
            .fillMaxWidth()
            .onFocusChanged { focused = it.isFocused }
            .onPreviewKeyEvent { event ->
                if (onStep == null || event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                when (event.key) {
                    Key.DirectionLeft -> { onStep(-1); true }
                    Key.DirectionRight -> { onStep(1); true }
                    else -> false
                }
            },
        shape = ClickableSurfaceDefaults.shape(RoundedCornerShape(28.dp)),
        colors = ClickableSurfaceDefaults.colors(
            containerColor = Color.Transparent,
            contentColor = MaterialTheme.colorScheme.onSurface,
            focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.85f),
            focusedContentColor = MaterialTheme.colorScheme.onSurface,
            pressedContainerColor = MaterialTheme.colorScheme.secondaryContainer,
        ),
        scale = ClickableSurfaceDefaults.scale(focusedScale = 1.02f),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier
                    .size(44.dp)
                    .background(
                        if (focused) MaterialTheme.colorScheme.primaryContainer
                        else MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.6f),
                        CircleShape,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    icon,
                    contentDescription = null,
                    modifier = Modifier.size(22.dp),
                    tint = if (focused) MaterialTheme.colorScheme.onPrimaryContainer
                    else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Spacer(Modifier.width(16.dp))
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.titleMedium)
                Text(
                    value,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                if (below != null) {
                    Spacer(Modifier.height(10.dp))
                    below()
                }
            }
            if (trailing != null) {
                Spacer(Modifier.width(16.dp))
                trailing()
            }
        }
    }
}

@Composable
private fun SteppedRow(
    icon: ImageVector,
    title: String,
    steps: List<Int>,
    current: Int,
    label: (Int) -> String,
    onSelect: (Int) -> Unit,
) {
    // Snap values that aren't on the scale (e.g. set over adb) to the nearest step.
    val index = steps.indices.minByOrNull { kotlin.math.abs(steps[it] - current) } ?: 0
    SettingRow(
        icon = icon,
        title = title,
        value = if (steps[index] == current) label(current) else "${label(current)} (custom)",
        onClick = { onSelect(steps[(index + 1) % steps.size]) },
        onStep = { delta -> onSelect(steps[(index + delta).coerceIn(0, steps.lastIndex)]) },
        below = { DotSlider(steps.size, index) },
    )
}

/** Projectivy-style stepped slider: a pill track with a dot per step and a bar thumb. */
@Composable
private fun DotSlider(stepCount: Int, index: Int) {
    val filled = MaterialTheme.colorScheme.primary
    val track = MaterialTheme.colorScheme.surfaceVariant
    val onFilled = MaterialTheme.colorScheme.onPrimary
    val onTrack = MaterialTheme.colorScheme.onSurfaceVariant
    Canvas(Modifier.fillMaxWidth().height(22.dp)) {
        val trackHeight = size.height * 0.62f
        val top = (size.height - trackHeight) / 2
        val radius = CornerRadius(trackHeight / 2)
        val gap = 6.dp.toPx()
        val step = if (stepCount > 1) (size.width - trackHeight) / (stepCount - 1) else 0f
        val thumbX = trackHeight / 2 + step * index
        drawRoundRect(track, Offset(thumbX + gap, top), Size(size.width - thumbX - gap, trackHeight), radius)
        if (thumbX - gap > 0) {
            drawRoundRect(filled, Offset(0f, top), Size(thumbX - gap, trackHeight), radius)
        }
        for (i in 0 until stepCount) {
            if (i == index) continue
            val x = trackHeight / 2 + step * i
            drawCircle(if (i < index) onFilled else onTrack, radius = 2.dp.toPx(), center = Offset(x, size.height / 2))
        }
        drawRoundRect(
            filled,
            Offset(thumbX - 2.dp.toPx(), 0f),
            Size(4.dp.toPx(), size.height),
            CornerRadius(2.dp.toPx()),
        )
    }
}

/** A compact segmented indicator for a small set of named choices. */
@Composable
private fun Segments(labels: List<String>, selected: Int) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        labels.forEachIndexed { i, label ->
            val active = i == selected
            Box(
                Modifier
                    .background(
                        if (active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant,
                        RoundedCornerShape(50),
                    )
                    .padding(horizontal = 12.dp, vertical = 4.dp),
            ) {
                Text(
                    label,
                    style = MaterialTheme.typography.labelMedium,
                    color = if (active) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun ServerDialog(config: AgentConfig, onDismiss: () -> Unit, onSave: (String, Int) -> Unit) {
    var host by remember { mutableStateOf(config.host) }
    var port by remember { mutableStateOf(config.flatbufferPort.toString()) }
    val candidate = config.copy(host = host.trim(), flatbufferPort = port.toIntOrNull() ?: -1)
    val error = candidate.validationError()?.takeIf { it.contains("Host", true) || it.contains("port", true) }
    val first = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        // The dialog's window attaches after the first frame.
        delay(150)
        runCatching { first.requestFocus() }
    }

    Dialog(onDismissRequest = onDismiss) {
        Surface(
            shape = RoundedCornerShape(28.dp),
            colors = SurfaceDefaults.colors(
                containerColor = MaterialTheme.colorScheme.surface,
                contentColor = MaterialTheme.colorScheme.onSurface,
            ),
        ) {
            Column(Modifier.width(420.dp).padding(28.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Text("Hyperion server", style = MaterialTheme.typography.headlineSmall)
                Text(
                    "Hyperion or HyperHDR with its FlatBuffers server enabled.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Field("Host", host, { host = it }, KeyboardType.Uri)
                Field("FlatBuffers port", port, { port = it.filter(Char::isDigit).take(5) }, KeyboardType.Number)
                if (error != null) {
                    Text(error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End)) {
                    OutlinedButton(onClick = onDismiss) { Text("Cancel") }
                    // Initial focus goes to Save: focusing a text field on TV opens the
                    // on-screen keyboard straight away, covering the dialog.
                    Button(
                        onClick = { if (error == null) onSave(candidate.host, candidate.flatbufferPort) },
                        enabled = error == null,
                        modifier = Modifier.focusRequester(first),
                    ) { Text("Save") }
                }
            }
        }
    }
}

/**
 * A text field that shows its value as a focusable pill and only becomes editable
 * when selected. On TV, focusing an editable field opens the on-screen keyboard
 * immediately, so editing starts on OK instead of on focus.
 */
@Composable
private fun Field(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    keyboardType: KeyboardType,
) {
    var editing by remember { mutableStateOf(false) }
    val editor = remember { FocusRequester() }
    val shape = RoundedCornerShape(14.dp)
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (editing) {
            LaunchedEffect(Unit) { runCatching { editor.requestFocus() } }
            var hadFocus by remember { mutableStateOf(false) }
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = keyboardType, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { editing = false }),
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                modifier = Modifier
                    .fillMaxWidth()
                    .focusRequester(editor)
                    .onFocusChanged {
                        if (it.isFocused) hadFocus = true else if (hadFocus) editing = false
                    }
                    .background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f), shape)
                    .border(2.dp, MaterialTheme.colorScheme.primary, shape)
                    .padding(horizontal = 16.dp, vertical = 12.dp),
            )
        } else {
            Surface(
                onClick = { editing = true },
                modifier = Modifier.fillMaxWidth(),
                shape = ClickableSurfaceDefaults.shape(shape),
                colors = ClickableSurfaceDefaults.colors(
                    containerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f),
                    contentColor = MaterialTheme.colorScheme.onSurface,
                    focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                    focusedContentColor = MaterialTheme.colorScheme.onSurface,
                ),
                border = ClickableSurfaceDefaults.border(
                    focusedBorder = Border(BorderStroke(2.dp, MaterialTheme.colorScheme.primary), shape = shape),
                ),
                scale = ClickableSurfaceDefaults.scale(focusedScale = 1f),
            ) {
                Text(
                    value.ifEmpty { "Not set" },
                    style = MaterialTheme.typography.bodyLarge,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                )
            }
        }
    }
}

/**
 * Whether the app will start at boot. TCL's app-boot control blocks third-party boot
 * broadcasts unless Settings.Global `tcl_test` is set (see the README), and the
 * battery-optimisation allowlist lets the app start its foreground service.
 */
private fun bootStatus(context: Context): String {
    val allowlisted = context.getSystemService(PowerManager::class.java)
        ?.isIgnoringBatteryOptimizations(context.packageName) == true
    val tclBlocked = Build.MANUFACTURER.equals("TCL", ignoreCase = true) &&
        !(Settings.Global.getInt(context.contentResolver, "tcl_test", 0) != 0 &&
            Settings.Global.getString(context.contentResolver, "test_config") == null)
    return when {
        tclBlocked -> "Blocked by TCL's app-boot control: adb shell settings put global tcl_test 1"
        !allowlisted -> "Starts at boot. Allowlist it for automatic restarts: adb shell cmd deviceidle whitelist +${context.packageName}"
        else -> "Ready: starts automatically after the TV boots"
    }
}
