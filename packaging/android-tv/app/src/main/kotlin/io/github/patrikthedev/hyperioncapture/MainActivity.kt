package io.github.patrikthedev.hyperioncapture

import android.app.Activity
import android.content.Intent
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.text.InputType
import android.util.TypedValue
import android.view.View
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.RadioGroup
import android.widget.ScrollView
import android.widget.TextView

/**
 * Settings and status screen.
 *
 * Also accepts headless configuration from adb, for example:
 * `adb shell am start -n io.github.patrikthedev.hyperioncapture/.MainActivity --es host 192.168.1.20`
 * Extras: host (string), port, priority, fps, output_height (int), capture_point (string),
 * enabled (boolean).
 */
class MainActivity : Activity() {
    private val handler = Handler(Looper.getMainLooper())
    private lateinit var statusView: TextView
    private lateinit var hostField: EditText
    private lateinit var portField: EditText
    private lateinit var priorityField: EditText
    private lateinit var fpsField: EditText
    private lateinit var heightField: EditText
    private lateinit var pointGroup: RadioGroup
    private lateinit var enabledBox: CheckBox

    private val refresh = object : Runnable {
        override fun run() {
            renderStatus()
            handler.postDelayed(this, 2_000)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        applyExtras(intent)
        setContentView(buildLayout())
        showConfig(AgentConfig.load(this))
        SupervisorService.start(this)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (applyExtras(intent)) showConfig(AgentConfig.load(this))
    }

    override fun onResume() {
        super.onResume()
        handler.post(refresh)
    }

    override fun onPause() {
        handler.removeCallbacks(refresh)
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
            capturePoint = extras.getString("capture_point") ?: current.capturePoint,
            enabled = extras.getBoolean("enabled", current.enabled),
        )
        if (updated == current) return false
        updated.save(this)
        AgentSupervisor.poke()
        return true
    }

    private fun buildLayout(): View {
        val padding = dp(32)
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(padding, padding, padding, padding)
        }
        column.addView(TextView(this).apply {
            text = getString(R.string.app_name)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 28f)
        })
        statusView = TextView(this).apply {
            typeface = Typeface.MONOSPACE
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            setPadding(0, dp(12), 0, dp(12))
        }
        column.addView(statusView)

        hostField = field(column, "Hyperion/HyperHDR host", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI)
        portField = field(column, "FlatBuffers port", InputType.TYPE_CLASS_NUMBER)
        priorityField = field(column, "Priority (100-199)", InputType.TYPE_CLASS_NUMBER)
        fpsField = field(column, "Frames per second (1-60)", InputType.TYPE_CLASS_NUMBER)
        heightField = field(column, "Output height (pixels)", InputType.TYPE_CLASS_NUMBER)

        column.addView(label("Capture point"))
        pointGroup = RadioGroup(this).apply { orientation = RadioGroup.HORIZONTAL }
        AgentConfig.CAPTURE_POINTS.forEachIndexed { index, point ->
            pointGroup.addView(RadioButton(this).apply {
                id = index + 1
                text = when (point) {
                    "auto" -> "Automatic (input signal, TV picture for menus)"
                    "output" -> "TV picture (60 fps, dim with HDR)"
                    else -> "Input signal only (30 fps)"
                }
                tag = point
            })
        }
        column.addView(pointGroup)

        enabledBox = CheckBox(this).apply { text = "Run the capture agent" }
        column.addView(enabledBox)

        val buttons = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        buttons.addView(Button(this).apply {
            text = "Save and restart agent"
            setOnClickListener { save() }
        })
        column.addView(buttons)
        return ScrollView(this).apply { addView(column) }
    }

    private fun field(parent: LinearLayout, title: String, type: Int): EditText {
        parent.addView(label(title))
        return EditText(this).apply {
            inputType = type
            isSingleLine = true
            parent.addView(this)
        }
    }

    private fun label(text: String) = TextView(this).apply {
        this.text = text
        setPadding(0, dp(8), 0, 0)
    }

    private fun showConfig(config: AgentConfig) {
        hostField.setText(config.host)
        portField.setText(config.flatbufferPort.toString())
        priorityField.setText(config.priority.toString())
        fpsField.setText(config.fps.toString())
        heightField.setText(config.outputHeight.toString())
        pointGroup.check(AgentConfig.CAPTURE_POINTS.indexOf(config.capturePoint).coerceAtLeast(0) + 1)
        enabledBox.isChecked = config.enabled
    }

    private fun save() {
        val point = pointGroup.findViewById<RadioButton>(pointGroup.checkedRadioButtonId)?.tag as? String
        val config = AgentConfig(
            enabled = enabledBox.isChecked,
            host = hostField.text.toString().trim(),
            flatbufferPort = portField.text.toString().toIntOrNull() ?: -1,
            priority = priorityField.text.toString().toIntOrNull() ?: -1,
            fps = fpsField.text.toString().toIntOrNull() ?: -1,
            capturePoint = point ?: "auto",
            outputHeight = heightField.text.toString().toIntOrNull() ?: -1,
        )
        config.save(this)
        AgentSupervisor.poke()
        renderStatus()
    }

    private fun renderStatus() {
        val status = AgentSupervisor.status
        val config = AgentConfig.load(this)
        val lines = buildList {
            add("Start at boot: " + bootStartStatus())
            add("adb:   ${status.adb}")
            add("Agent: ${status.agent}")
            config.validationError()?.let { add("Settings: $it") }
            if (status.logTail.isNotBlank()) {
                add("")
                add(status.logTail)
            }
        }
        statusView.text = lines.joinToString("\n")
    }

    /**
     * TCL's app-boot control blocks BOOT_COMPLETED for third-party apps. Setting
     * Settings.Global `tcl_test` to 1 (with `test_config` unset) makes it fall back
     * to its built-in default, which disables that control. See the README.
     */
    private fun bootStartStatus(): String {
        if (!Build.MANUFACTURER.equals("TCL", ignoreCase = true)) return "boot receiver"
        val tclTest = Settings.Global.getInt(contentResolver, "tcl_test", 0)
        val testConfig = Settings.Global.getString(contentResolver, "test_config")
        return if (tclTest != 0 && testConfig == null) {
            "OK (TCL app-boot control off; takes effect after a reboot)"
        } else {
            "BLOCKED by TCL app-boot control. Run: adb shell settings put global tcl_test 1"
        }
    }

    private fun dp(value: Int) =
        TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value.toFloat(), resources.displayMetrics).toInt()
}
