package io.github.patrikthedev.hyperioncapture

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import io.github.patrikthedev.hyperioncapture.ui.HyperionCaptureTheme
import io.github.patrikthedev.hyperioncapture.ui.MainScreen

/**
 * Settings and status screen.
 *
 * Also accepts headless configuration from adb, for example:
 * `adb shell am start -n io.github.patrikthedev.hyperioncapture/.MainActivity --es host 192.168.1.20`
 * Extras: host (string), port, priority, fps, output_height, hdr_white_nits (int),
 * capture_point (string), enabled (boolean).
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        applyExtras(intent)
        SupervisorService.start(this)
        setContent {
            HyperionCaptureTheme { MainScreen() }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // The screen follows SharedPreferences, so saving is enough to refresh it.
        applyExtras(intent)
    }

    override fun onResume() {
        super.onResume()
        AgentSupervisor.interactive = true
        AgentSupervisor.poke()
    }

    override fun onPause() {
        AgentSupervisor.interactive = false
        super.onPause()
    }

    /** Saves any configuration passed as intent extras. Returns true when something changed. */
    private fun applyExtras(intent: Intent?): Boolean {
        val extras = intent?.extras ?: return false
        val current = AgentConfig.load(this)
        val updated = current.copy(
            host = extras.getString("host") ?: current.host,
            flatbufferPort = extras.getInt("port", current.flatbufferPort),
            priority = extras.getInt("priority", current.priority),
            fps = extras.getInt("fps", current.fps),
            outputHeight = extras.getInt("output_height", current.outputHeight),
            hdrWhiteNits = extras.getInt("hdr_white_nits", current.hdrWhiteNits),
            capturePoint = extras.getString("capture_point") ?: current.capturePoint,
            enabled = extras.getBoolean("enabled", current.enabled),
        )
        if (updated == current) return false
        updated.save(this)
        AgentSupervisor.poke()
        return true
    }
}
