package io.github.patrikthedev.hyperioncapture

import android.content.Context

/** Agent settings, stored in SharedPreferences and turned into a validated command line. */
data class AgentConfig(
    val enabled: Boolean,
    val host: String,
    val flatbufferPort: Int,
    val priority: Int,
    val fps: Int,
    val capturePoint: String,
    val outputHeight: Int,
    /** HDR level, in nits, shown as full SDR white when tone-mapping HDR input. */
    val hdrWhiteNits: Int,
) {
    /** Returns why the configuration can't be used, or null when it is valid. */
    fun validationError(): String? = when {
        host.isBlank() -> "Set the Hyperion/HyperHDR host."
        !HOST_PATTERN.matches(host) -> "Host must be a hostname or IPv4 address."
        flatbufferPort !in 1..65_535 -> "FlatBuffers port must be 1-65535."
        priority !in 100..199 -> "Priority must be 100-199 for FlatBuffers."
        fps !in 1..60 -> "FPS must be 1-60."
        capturePoint !in CAPTURE_POINTS -> "Capture point must be auto, output, source or ps5."
        outputHeight !in 1..1080 -> "Output height must be 1-1080."
        hdrWhiteNits !in 50..1000 -> "HDR white level must be 50-1000 nits."
        else -> null
    }

    /**
     * Agent arguments. Every value is validated above, so none of them can carry
     * shell syntax; they are still single-quoted defensively.
     */
    fun arguments(): List<String> = listOf(
        "--capture", "mediatek",
        "--hyperion-url", "http://$host:8090/",
        "--hyperion-flatbuffer-port", flatbufferPort.toString(),
        "--priority", priority.toString(),
        "--fps", fps.toString(),
        "--mtk-capture-point", capturePoint,
        "--output-height", outputHeight.toString(),
        "--hdr-white-nits", hdrWhiteNits.toString(),
    )

    fun save(context: Context) {
        prefs(context).edit()
            .putBoolean(KEY_ENABLED, enabled)
            .putString(KEY_HOST, host.trim())
            .putInt(KEY_PORT, flatbufferPort)
            .putInt(KEY_PRIORITY, priority)
            .putInt(KEY_FPS, fps)
            .putString(KEY_POINT, capturePoint)
            .putInt(KEY_HEIGHT, outputHeight)
            .putInt(KEY_HDR_WHITE, hdrWhiteNits)
            .apply()
    }

    companion object {
        val CAPTURE_POINTS = listOf("auto", "output", "source", "ps5")
        private val HOST_PATTERN = Regex("^[A-Za-z0-9]([A-Za-z0-9.-]{0,251}[A-Za-z0-9])?$")

        private const val PREFS = "agent"
        const val KEY_ENABLED = "enabled"
        const val KEY_HOST = "host"
        const val KEY_PORT = "port"
        const val KEY_PRIORITY = "priority"
        const val KEY_FPS = "fps"
        const val KEY_POINT = "capture_point"
        const val KEY_HEIGHT = "output_height"
        const val KEY_HDR_WHITE = "hdr_white_nits"

        val DEFAULT = AgentConfig(
            enabled = true,
            host = "",
            flatbufferPort = 19_400,
            priority = 150,
            fps = 60,
            capturePoint = "auto",
            outputHeight = 180,
            hdrWhiteNits = 203,
        )

        fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

        fun load(context: Context): AgentConfig {
            val p = prefs(context)
            return AgentConfig(
                enabled = p.getBoolean(KEY_ENABLED, DEFAULT.enabled),
                host = p.getString(KEY_HOST, DEFAULT.host).orEmpty(),
                flatbufferPort = p.getInt(KEY_PORT, DEFAULT.flatbufferPort),
                priority = p.getInt(KEY_PRIORITY, DEFAULT.priority),
                fps = p.getInt(KEY_FPS, DEFAULT.fps),
                capturePoint = p.getString(KEY_POINT, DEFAULT.capturePoint).orEmpty(),
                outputHeight = p.getInt(KEY_HEIGHT, DEFAULT.outputHeight),
                hdrWhiteNits = p.getInt(KEY_HDR_WHITE, DEFAULT.hdrWhiteNits),
            )
        }
    }
}
