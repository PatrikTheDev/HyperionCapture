package io.github.patrikthedev.hyperioncapture

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import java.io.File

/** Runs on the existing supervisor thread. Only a real boot arms a recovery window. */
internal object BootRecovery {
    private const val TAG = "CaptureBoot"
    private const val WIFI_ADB = "adb_wifi_enabled"
    private const val OWNED = "wireless_enabled_by_capture"
    private fun prefs(context: Context) = context.getSharedPreferences("boot_recovery", Context.MODE_PRIVATE)
    private fun boot(context: Context) = Settings.Global.getInt(context.contentResolver, Settings.Global.BOOT_COUNT, -1)
    private fun granted(context: Context) =
        context.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS) == PackageManager.PERMISSION_GRANTED

    fun arm(context: Context) {
        if (!granted(context)) return
        val state = prefs(context)
        val current = boot(context)
        if (current < 0 || state.getInt("boot", -1) == current) return
        state.edit().putInt("boot", current).putInt("attempts", 0)
            .putLong("start", SystemClock.elapsedRealtime()).putLong("next", 0L)
            .putBoolean("done", false).apply()
    }

    fun connected(context: Context) {
        val state = prefs(context)
        if (state.getBoolean(OWNED, false)) restoreWireless(context)
        if (!state.getBoolean("done", true)) {
            state.edit().putBoolean("done", true).apply()
            Log.i(TAG, "Local ADB connected after boot")
        }
    }

    private fun restoreWireless(context: Context) {
        val state = prefs(context)
        if (!state.getBoolean(OWNED, false) || !granted(context)) return
        runCatching {
            if (Settings.Global.putInt(context.contentResolver, WIFI_ADB, 0)) {
                state.edit().remove(OWNED).apply()
            }
        }.onFailure { Log.w(TAG, "Could not restore Wireless debugging") }
    }

    private fun wifi(context: Context): Boolean {
        val cm = context.getSystemService(ConnectivityManager::class.java)
        return cm.getNetworkCapabilities(cm.activeNetwork)?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true
    }

    fun checkWireless(context: Context) {
        check(granted(context) && wifi(context))
        check(Settings.Global.getInt(context.contentResolver, WIFI_ADB, 0) == 1)
        val port = checkNotNull(LocalWirelessAdb.findPort(context))
        LocalWirelessAdb.authenticate(port, File(context.filesDir, "adbkey"), restore = false)
    }

    fun tryRestore(context: Context) {
        val state = prefs(context)
        if (!granted(context)) return
        restoreWireless(context)
        val now = SystemClock.elapsedRealtime()
        val attempts = state.getInt("attempts", 0)
        if (!RecoveryPolicy.eligible(
                state.getInt("boot", -1), boot(context), state.getBoolean("done", true),
                now - state.getLong("start", 0), now >= state.getLong("next", 0), attempts,
            )) return
        val resolver = context.contentResolver
        fun enabled(key: String) = Settings.Global.getInt(resolver, key, 0) == 1
        fun allowed() = granted(context) && wifi(context) &&
            AgentConfig.load(context).let { it.enabled && it.validationError() == null }
        if (!allowed()) return
        val key = File(context.filesDir, "adbkey")
        if (!key.isFile) return
        state.edit().putInt("attempts", attempts + 1).putLong("next", now + 45_000).apply()
        try {
            if (!enabled(WIFI_ADB)) {
                if (!state.edit().putBoolean(OWNED, true).commit()) return
                check(Settings.Global.putInt(resolver, WIFI_ADB, 1))
            }
            val port = LocalWirelessAdb.findPort(context) ?: return
            if (!allowed() || !enabled(WIFI_ADB)) return
            LocalWirelessAdb.authenticate(port, key, restore = true)
            Log.i(TAG, "Requested local ADB on 5555, waiting for the supervisor to verify")
        } finally {
            restoreWireless(context)
        }
    }
}

internal object RecoveryPolicy {
    fun eligible(armed: Int, boot: Int, done: Boolean, ageMs: Long, due: Boolean, attempts: Int) =
        boot >= 0 && armed == boot && !done && ageMs in 0L..600_000L && due && attempts in 0..2

    fun localPort(port: Int, onThisDevice: Boolean) = onThisDevice && port in 1024..65535 && port != 5555
}
