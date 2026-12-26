package io.github.patrikthedev.hyperioncapture

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * Starts the supervisor service after boot and after an app update.
 *
 * On TCL TVs, TCL's app-boot control blocks this broadcast for third-party apps
 * unless it's disabled (see the README); the settings screen shows which state
 * the TV is in.
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED -> {
                BootRecovery.arm(context)
                SupervisorService.start(context)
            }
            Intent.ACTION_MY_PACKAGE_REPLACED -> SupervisorService.start(context)
        }
    }
}
