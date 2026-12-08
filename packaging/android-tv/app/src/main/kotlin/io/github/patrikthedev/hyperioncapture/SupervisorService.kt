package io.github.patrikthedev.hyperioncapture

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder

/**
 * Foreground service that keeps the app process, and with it the supervisor
 * thread, alive so the agent is restarted if it ever exits.
 */
class SupervisorService : Service() {
    override fun onCreate() {
        super.onCreate()
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, "Capture agent", NotificationManager.IMPORTANCE_MIN),
        )
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_menu_view)
            .setContentTitle(getString(R.string.app_name))
            .setContentText("Keeping the capture agent running")
            .setOngoing(true)
            .build()
        startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        AgentSupervisor.start(applicationContext)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        AgentSupervisor.poke()
        return START_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val CHANNEL = "agent"
        private const val NOTIFICATION_ID = 1

        /**
         * Starts the foreground service. Android refuses that from the background unless
         * the app is exempt (e.g. on the battery-optimisation allowlist), which also
         * happens when TCL delays BOOT_COMPLETED past its grace period. In that case the
         * supervisor runs without the service: the agent keeps running on its own, and
         * only automatic restarts of a crashed agent depend on this process staying alive.
         */
        fun start(context: Context) {
            try {
                context.startForegroundService(Intent(context, SupervisorService::class.java))
            } catch (e: IllegalStateException) {
                // ForegroundServiceStartNotAllowedException extends IllegalStateException.
                android.util.Log.w("SupervisorService", "foreground service refused; running supervisor directly", e)
                AgentSupervisor.start(context)
            }
        }
    }
}
