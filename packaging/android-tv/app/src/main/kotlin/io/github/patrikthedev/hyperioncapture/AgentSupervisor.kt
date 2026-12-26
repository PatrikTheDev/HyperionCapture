package io.github.patrikthedev.hyperioncapture

import android.content.Context
import android.util.Log
import dadb.AdbKeyPair
import dadb.Dadb
import java.io.File
import java.net.ConnectException
import java.security.MessageDigest

/**
 * Keeps the native agent running as the `shell` user.
 *
 * Only `shell` (not ordinary apps) may call the MediaTek capture HAL, so the app
 * connects to the TV's own adbd on 127.0.0.1:5555 with its own key (approved
 * once on the TV), pushes the bundled agent to /data/local/tmp, and starts it
 * with `setsid nohup` so it outlives the adb session. One background thread
 * re-checks every few seconds and restarts the agent if it is missing or its
 * settings changed.
 */
object AgentSupervisor {
    private const val TAG = "AgentSupervisor"
    private const val ADB_HOST = "127.0.0.1"
    private const val ADB_PORT = 5555
    private const val TICK_MS = 10_000L
    private const val INTERACTIVE_TICK_MS = 2_000L
    private val ORIGIN = Regex("capture source changed origin=(.+)$")
    private const val CONNECT_TIMEOUT_MS = 5_000
    private const val SOCKET_TIMEOUT_MS = 60_000
    private const val ASSET = "hyperion-capture"
    const val REMOTE_DIR = "/data/local/tmp"
    const val REMOTE_BINARY = "$REMOTE_DIR/hyperion-capture"
    const val REMOTE_LOG = "$REMOTE_DIR/hyperion-capture.log"
    private const val REMOTE_ARGS = "$REMOTE_DIR/hyperion-capture.args"
    private const val EXECUTABLE_MODE = 493 // 0755
    private val ANSI = Regex("\u001B\\[[0-9;]*m")

    /** Agent lifecycle as shown by the settings screen. */
    enum class AgentState { Unknown, Disabled, NotConfigured, Starting, Running }

    /** Snapshot shown by the settings screen. */
    data class Status(
        val adbConnected: Boolean = false,
        val adb: String = "Not started",
        val agentState: AgentState = AgentState.Unknown,
        val agent: String = "Unknown",
        /** The agent's latest "capture source changed" origin, e.g. "source point, HDR10". */
        val origin: String? = null,
        /** True when the agent's most recent log line is a failed publish to Hyperion. */
        val publishFailing: Boolean = false,
        val logTail: String = "",
    )

    @Volatile
    var status = Status()
        private set

    /** Set while the settings screen is visible, to refresh status more often. */
    @Volatile
    var interactive = false

    private val lock = Object()
    private var thread: Thread? = null
    private var dadb: Dadb? = null
    private lateinit var appContext: Context

    /** Starts the supervisor thread once per process; later calls are no-ops. */
    fun start(context: Context) {
        synchronized(lock) {
            if (thread?.isAlive == true) return
            appContext = context.applicationContext
            thread = Thread(::loop, "agent-supervisor").apply {
                isDaemon = true
                start()
            }
        }
    }

    /** Re-checks immediately, e.g. after the settings changed. */
    fun poke() {
        synchronized(lock) { lock.notifyAll() }
    }

    @Volatile
    private var restartRequested = false

    /** Restarts the agent on the next tick (which runs immediately). */
    fun restart() {
        restartRequested = true
        poke()
    }

    private fun loop() {
        while (true) {
            try {
                tick()
            } catch (e: Exception) {
                Log.w(TAG, "supervisor tick failed", e)
                status = status.copy(adbConnected = false, adb = describe(e))
                closeConnection()
            }
            synchronized(lock) { lock.wait(if (interactive) INTERACTIVE_TICK_MS else TICK_MS) }
        }
    }

    private fun tick() {
        val config = AgentConfig.load(appContext)
        val error = config.validationError()
        val wanted = config.enabled && error == null
        val adb = try {
            connection()
        } catch (e: Exception) {
            if (wanted && generateSequence<Throwable>(e) { it.cause }.any { it is ConnectException }) {
                BootRecovery.tryRestore(appContext)
            }
            throw e
        }
        BootRecovery.connected(appContext)
        val pid = adb.run("pidof hyperion-capture || true")

        if (!wanted) {
            if (pid.isNotEmpty()) stopAgent(adb)
            status = if (config.enabled) {
                status.copy(agentState = AgentState.NotConfigured, agent = error ?: "Not configured")
            } else {
                status.copy(agentState = AgentState.Disabled, agent = "Disabled")
            }
        } else {
            val arguments = config.arguments().joinToString(" ") { quote(it) }
            val binaryChanged = ensureBinary(adb, runningPid = pid)
            val startedWith = adb.run("cat $REMOTE_ARGS 2>/dev/null || true")
            val restart = restartRequested.also { restartRequested = false }
            if (pid.isEmpty() || binaryChanged || restart || startedWith != arguments) {
                if (pid.isNotEmpty()) stopAgent(adb)
                startAgent(adb, arguments)
                status = status.copy(agentState = AgentState.Starting, agent = "Starting", origin = null)
            } else {
                status = status.copy(agentState = AgentState.Running, agent = "Running (pid $pid)")
            }
        }
        val log = adb.run("tail -n 8 $REMOTE_LOG 2>/dev/null || true").replace(ANSI, "")
        val originLine = adb.run("grep 'capture source changed' $REMOTE_LOG 2>/dev/null | tail -n 1 || true")
        status = status.copy(
            logTail = log,
            origin = ORIGIN.find(originLine.replace(ANSI, "").trim())?.groupValues?.get(1) ?: status.origin,
            publishFailing = log.lineSequence().lastOrNull { it.isNotBlank() }
                ?.contains("failed to publish frame") == true,
        )
    }

    private fun connection(): Dadb {
        dadb?.let { return it }
        status = status.copy(
            adb = "Connecting to $ADB_HOST:$ADB_PORT. If the TV asks \"Allow USB debugging?\", " +
                "tick \"Always allow\" and accept.",
        )
        val keys = keyPair()
        // Bounded timeouts so one stuck call can't freeze the supervisor; the loop
        // reconnects on the next tick. The socket timeout also bounds the wait for
        // the user to approve the key on first connection.
        val created = Dadb.create(ADB_HOST, ADB_PORT, keys, CONNECT_TIMEOUT_MS, SOCKET_TIMEOUT_MS)
        // The connection and key exchange happen on first use.
        try {
            val user = created.shell("id -u").output.trim()
            check(user == "2000") { "adb shell runs as uid $user, expected shell (2000)" }
        } catch (e: Exception) {
            runCatching { created.close() }
            throw e
        }
        dadb = created
        status = status.copy(adbConnected = true, adb = "Connected as shell")
        return created
    }

    private fun keyPair(): AdbKeyPair {
        val private = File(appContext.filesDir, "adbkey")
        val public = File(appContext.filesDir, "adbkey.pub")
        if (!private.exists() || !public.exists()) AdbKeyPair.generate(private, public)
        return AdbKeyPair.read(private, public)
    }

    /** Pushes the bundled agent when the TV's copy differs. Returns true when it pushed. */
    private fun ensureBinary(adb: Dadb, runningPid: String): Boolean {
        val local = File(appContext.filesDir, ASSET)
        val expected = bundledSha256(local)
        val remote = adb.run("sha256sum $REMOTE_BINARY 2>/dev/null || true").substringBefore(' ')
        if (remote == expected) return false
        // A running executable can't be overwritten (ETXTBSY), so stop it first.
        if (runningPid.isNotEmpty()) stopAgent(adb)
        adb.push(local, REMOTE_BINARY, EXECUTABLE_MODE, System.currentTimeMillis())
        Log.i(TAG, "pushed agent $expected")
        return true
    }

    @Volatile
    private var bundledHash: String? = null

    /** Extracts the asset to app storage once per process and returns its SHA-256. */
    private fun bundledSha256(target: File): String {
        bundledHash?.let { return it }
        val bytes = appContext.assets.open(ASSET).use { it.readBytes() }
        val hash = sha256(bytes)
        if (!target.exists() || sha256(target.readBytes()) != hash) target.writeBytes(bytes)
        bundledHash = hash
        return hash
    }

    private fun startAgent(adb: Dadb, arguments: String) {
        // Only the agent may be backgrounded. Backgrounding a whole `a && b && c &`
        // chain leaves a subshell holding adb's output pipe for as long as the agent
        // runs, and the shell call then never returns.
        adb.run(
            "printf '%s' ${quote(arguments)} > $REMOTE_ARGS; " +
                "cd $REMOTE_DIR; NO_COLOR=1 RUST_LOG=info setsid nohup $REMOTE_BINARY $arguments " +
                "> $REMOTE_LOG 2>&1 < /dev/null &",
        )
        Log.i(TAG, "started agent: $arguments")
    }

    /**
     * Stops the agent with SIGTERM so it closes its HAL capture session (the HAL
     * keeps a killed client's session, and they run out), waits up to 3 seconds,
     * and only then falls back to SIGKILL.
     */
    private fun stopAgent(adb: Dadb) {
        adb.run(
            "pids=\$(pidof hyperion-capture); [ -z \"\$pids\" ] && exit 0; kill \$pids; " +
                "for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do " +
                "pidof hyperion-capture >/dev/null || exit 0; sleep 0.2; done; " +
                "kill -9 \$(pidof hyperion-capture) 2>/dev/null; true",
        )
    }

    private fun closeConnection() {
        runCatching { dadb?.close() }
        dadb = null
    }

    private fun Dadb.run(command: String): String = shell(command).allOutput.trim()

    private fun describe(e: Exception): String = when (e) {
        is ConnectException ->
            "adbd isn't reachable on $ADB_HOST:$ADB_PORT. Enable USB debugging in Developer options."
        else -> "adb error: ${e.message ?: e.javaClass.simpleName}"
    }

    private fun quote(value: String) = "'" + value.replace("'", "'\\''") + "'"

    private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").apply { update(bytes) }.hex()

    private fun MessageDigest.hex() = digest().joinToString("") { "%02x".format(it) }
}
