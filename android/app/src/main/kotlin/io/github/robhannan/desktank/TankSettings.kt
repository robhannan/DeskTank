package io.github.robhannan.desktank

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.widget.Toast
import java.util.function.Consumer

/** Supplies Android preferences and actions to the settings window drawn by Rust. */
internal class TankSettings(
    private val activity: Activity,
    private val token: Long,
    private val television: Boolean,
    private val visibilityChanged: (Boolean) -> Unit,
    private val changeOrientation: (Boolean) -> Unit,
) {
    private sealed interface NewTank {
        data class Scale(val value: Int) : NewTank
        data class Orientation(val tall: Boolean) : NewTank
    }

    private val prefs = Native.preferences(activity)
    private val dreamPrefs = activity.getSharedPreferences(DeskTankDream.PREFS, Context.MODE_PRIVATE)
    private val dream = ComponentName(activity, DeskTankDream::class.java)
    private val picker = Intent(Settings.ACTION_DREAM_SETTINGS)
    private val main = Handler(Looper.getMainLooper())
    private var session: Any? = null
    private var confirmation: NewTank? = null
    private var tankIsTall: Boolean? = null
    private var requestedTall: Boolean? = null
    var deferScale = false
        private set
    var isOpen = false
        private set

    private val scaleValues = listOf(0, 2, 4, 6, 8)
    private val backendValues = listOf("auto", "vulkan", "gl")
    private val backendLabels = listOf(R.string.auto, R.string.vulkan, R.string.opengl_es)
    private val scaleListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (isOpen && confirmation == null && (key == Native.SCALE || key == Native.PENDING_SCALE)) {
            update()
        }
    }

    fun resume() {
        val current = Any()
        session = current
        Native.setSettingsListener(token, Consumer { event ->
            // Drop callbacks queued by the render thread before a pause,
            // except a close: the window is already gone in Rust.
            main.post { if (isOpen && (session === current || event == "closed")) handle(event) }
        })
        prefs.registerOnSharedPreferenceChangeListener(scaleListener)
        if (isOpen) Native.openSettings(token, rows())
    }

    fun pause() {
        session = null
        prefs.unregisterOnSharedPreferenceChangeListener(scaleListener)
        // The host's stopped callback clears the native listener and window.
    }

    fun open(deferScale: Boolean = false) {
        this.deferScale = deferScale
        if (isOpen) return
        isOpen = true
        visibilityChanged(true)
        if (session != null) Native.openSettings(token, rows())
    }

    /** Forwards a key; if Rust has no window to take it, settings are closed here too. */
    fun key(keyCode: Int) {
        if (!Native.settingsKey(token, keyCode) && isOpen) {
            confirmation = null
            isOpen = false
            visibilityChanged(false)
        }
    }

    fun setTankOrientation(tall: Boolean) {
        if (tankIsTall == tall) return
        tankIsTall = tall
        if (isOpen) update()
    }

    fun orientationResolved(tall: Boolean) {
        if (requestedTall != tall) {
            Toast.makeText(activity, R.string.orientation_failed, Toast.LENGTH_LONG).show()
        }
        requestedTall = null
    }

    private fun handle(event: String) {
        val fields = event.split('\t')
        val key = fields.getOrNull(1)
        val value = fields.getOrNull(2)
        when (fields[0]) {
            "closed" -> {
                if (confirmation != null) {
                    confirmation = null
                    Native.openSettings(token, rows())
                } else {
                    isOpen = false
                    visibilityChanged(false)
                }
                return
            }
            "toggle" -> if (confirmation == null && (value == "0" || value == "1")) {
                when (key) {
                    Native.EASY_MODE, Native.OLED -> {
                        prefs.edit().putBoolean(key, value == "1").apply()
                        Native.applyLivePreference(activity, key)
                    }
                    DeskTankDream.KEY_TOUR, DeskTankDream.KEY_TOUR_CARD ->
                        dreamPrefs.edit().putBoolean(key, value == "1").apply()
                }
            }
            "choice" -> {
                val step = value?.toIntOrNull()
                if (step != -1 && step != 1) return
                when (key) {
                    Native.SCALE -> if (confirmation !is NewTank.Orientation) stepScale(step)
                    ORIENTATION -> if (!television && requestedTall == null && confirmation !is NewTank.Scale) {
                        val current = tankIsTall ?: return
                        confirmation = if (confirmation == null) NewTank.Orientation(!current) else null
                    }
                    Native.BACKEND -> if (confirmation == null) {
                        val next = stepIndex(backendIndex(), step, backendValues.size)
                        prefs.edit().putString(Native.BACKEND, backendValues[next]).apply()
                    }
                }
            }
            "press" -> when (key) {
                "start" -> startNewTank()
                "cancel" -> confirmation = null
                "picker" -> openSystemPicker()
                "select_dream" -> useDeskTank()
            }
        }
        update()
    }

    private fun startNewTank() {
        val change = confirmation
        confirmation = null
        when (change) {
            is NewTank.Scale -> {
                prefs.edit().putInt(Native.PENDING_SCALE, change.value).apply()
                if (!deferScale) Native.applyPendingScale(activity, token)
            }
            is NewTank.Orientation -> {
                requestedTall = change.tall
                changeOrientation(change.tall)
            }
            null -> Unit
        }
    }

    private fun update() = Native.updateSettings(token, rows())

    private fun appliedScale() = prefs.getInt(Native.SCALE, 0)

    private fun requestedScale() = prefs.getInt(Native.PENDING_SCALE, appliedScale())

    private fun scaleLabel(value: Int) =
        if (value == 0) activity.getString(R.string.auto) else activity.getString(R.string.scale_factor, value)

    private fun backendIndex() = backendValues.indexOf(prefs.getString(Native.BACKEND, "auto")).coerceAtLeast(0)

    private fun stepIndex(index: Int, step: Int, size: Int) = (index + step + size) % size

    private fun stepScale(step: Int) {
        val candidate = (confirmation as? NewTank.Scale)?.value
        val current = scaleValues.indexOf(candidate ?: requestedScale()).coerceAtLeast(0)
        val next = scaleValues[stepIndex(current, step, scaleValues.size)]
        if (next == appliedScale()) {
            // Selecting the current tank's scale cancels any queued replacement.
            confirmation = null
            prefs.edit().remove(Native.PENDING_SCALE).apply()
        } else {
            confirmation = NewTank.Scale(next)
        }
    }

    private fun rows() = buildString {
        val candidate = confirmation
        if (candidate != null) {
            append("title\t").append(activity.getString(R.string.scale_confirm_title))
            when (candidate) {
                is NewTank.Scale -> row("choice", Native.SCALE, R.string.scale, scaleLabel(candidate.value))
                is NewTank.Orientation -> orientationRow(candidate.tall)
            }
            row("text", "scale_warning", R.string.scale_confirm)
            row("button", "start", R.string.start_new_tank)
            row("button", "cancel", android.R.string.cancel)
            return@buildString
        }

        append("title\t").append(activity.getString(R.string.settings))
        row("choice", Native.SCALE, R.string.scale, scaleLabel(requestedScale()))
        if (prefs.contains(Native.PENDING_SCALE)) row("text", "scale_pending", R.string.scale_pending)
        if (!television) tankIsTall?.let { orientationRow(it) }
        row("choice", Native.BACKEND, R.string.backend, activity.getString(backendLabels[backendIndex()]))
        row("text", "backend_restart", R.string.backend_restart)
        toggle(Native.EASY_MODE, R.string.easy_mode, prefs, false)
        toggle(Native.OLED, R.string.oled_mode, prefs, false)
        row("heading", "screensaver", R.string.screensaver)
        toggle(DeskTankDream.KEY_TOUR, R.string.screensaver_tour, dreamPrefs, true)
        toggle(DeskTankDream.KEY_TOUR_CARD, R.string.screensaver_tour_card, dreamPrefs, false)
        screensaverRows()
    }

    private fun StringBuilder.orientationRow(tall: Boolean) {
        val label = activity.getString(if (tall) R.string.portrait else R.string.landscape)
        row("choice", ORIENTATION, R.string.orientation, label)
    }

    private fun StringBuilder.row(kind: String, key: String, label: Int, value: String? = null) =
        row(kind, key, activity.getString(label), value)

    private fun StringBuilder.row(kind: String, key: String, label: String, value: String? = null) {
        append('\n').append(kind).append('\t').append(key).append('\t').append(label)
        if (value != null) append('\t').append(value)
    }

    private fun StringBuilder.toggle(key: String, label: Int, prefs: SharedPreferences, default: Boolean) {
        row("toggle", key, label, if (prefs.getBoolean(key, default)) "1" else "0")
    }

    private fun StringBuilder.screensaverRows() {
        val selected = Settings.Secure.getString(activity.contentResolver, SCREENSAVER_COMPONENTS)
            .orEmpty().split(',').any { ComponentName.unflattenFromString(it) == dream }
        val status = if (selected) R.string.screensaver_selected else R.string.screensaver_not_selected
        row("text", "dream_status", status)
        when {
            picker.resolveActivity(activity.packageManager) != null ->
                row("button", "picker", R.string.screensaver_picker)
            !television -> row("text", "picker_unavailable", R.string.screensaver_unavailable)
            activity.checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS) == PackageManager.PERMISSION_GRANTED ->
                row("button", "select_dream", R.string.screensaver_use_desktank)
            else -> {
                row("text", "grant_help", R.string.screensaver_grant)
                row("text", "grant_command", activity.getString(R.string.screensaver_grant_command, activity.packageName))
            }
        }
    }

    private fun openSystemPicker() {
        try {
            activity.startActivity(picker)
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(activity, R.string.screensaver_unavailable, Toast.LENGTH_LONG).show()
        }
    }

    private fun useDeskTank() {
        val saved = try {
            val resolver = activity.contentResolver
            Settings.Secure.putString(resolver, SCREENSAVER_COMPONENTS, dream.flattenToShortString()) &&
                Settings.Secure.putInt(resolver, SCREENSAVER_ENABLED, 1)
        } catch (_: SecurityException) {
            false
        }
        if (!saved) Toast.makeText(activity, R.string.screensaver_set_failed, Toast.LENGTH_LONG).show()
    }

    private companion object {
        const val ORIENTATION = "orientation"
        const val SCREENSAVER_COMPONENTS = "screensaver_components"
        const val SCREENSAVER_ENABLED = "screensaver_enabled"
    }
}
