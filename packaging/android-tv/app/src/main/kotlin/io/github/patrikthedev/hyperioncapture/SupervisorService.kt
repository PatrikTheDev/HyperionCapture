package io.github.patrikthedev.hyperioncapture

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import java.io.FileDescriptor
import java.io.PrintWriter
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Foreground service that keeps the app process, and with it the supervisor
 * thread, alive so the agent is restarted if it ever exits.
 */
class SupervisorService : Service() {
    private val checking = AtomicBoolean()

    // Android's privileged application diagnostics. No setting changes or ADB service requests.
    override fun dump(fd: FileDescriptor, writer: PrintWriter, args: Array<out String>?) {
        if (args?.singleOrNull() != "--check-local-adb" || !checking.compareAndSet(false, true)) return
        val context = applicationContext
        Thread({
            try {
                BootRecovery.checkWireless(context)
                Log.i("CaptureBoot", "Local wireless ADB authenticated with the existing key")
            } catch (e: Exception) {
                Log.w("CaptureBoot", "Local wireless ADB check failed: ${e.javaClass.simpleName}")
            } finally {
                checking.set(false)
            }
        }, "capture-adb-check").start()
        writer.println("Local ADB check started")
    }

    override fun onCreate() {
        super.onCreate()
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, "Capture agent", NotificationManager.IMPORTANCE_MIN),
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Each startForegroundService call needs a matching promotion, even on a running service.
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_menu_view)
            .setContentTitle(getString(R.string.app_name))
            .setContentText("Keeping the capture agent running")
            .setOngoing(true)
            .build()
        startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        AgentSupervisor.start(applicationContext)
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
