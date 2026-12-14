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
    private val refreshOrientation: () -> Unit,
) {
    private sealed interface NewTank {
        val preset: Int

        data class Scale(val value: Int, override val preset: Int = -1) : NewTank
        data class Orientation(val tall: Boolean, override val preset: Int = -1) : NewTank
        data class Preset(override val preset: Int = 0) : NewTank
    }

    private val prefs = Native.preferences(activity)
    private val dreamPrefs = activity.getSharedPreferences(DeskTankDream.PREFS, Context.MODE_PRIVATE)
    private val dream = ComponentName(activity, DeskTankDream::class.java)
    private val picker = Intent(Settings.ACTION_DREAM_SETTINGS)
    private val main = Handler(Looper.getMainLooper())
    private val presets by lazy { Native.presets }
    private var session: Any? = null
    private var confirmation: NewTank? = null

    /** The UI size row stepped: [update] sends the size with the rows, as one command. */
    private var uiSizeStepped = false
    private var tankIsTall: Boolean? = null
    private var requestedTall: Boolean? = null
    var deferScale = false
        private set
    var isOpen = false
        private set

    private val scaleValues = listOf(0, 2, 4, 6, 8)
    private val backendValues = listOf("auto", "vulkan", "gl")
    private val backendLabels = listOf(R.string.auto, R.string.vulkan, R.string.opengl_es)
    private val fieldOverlays = listOf(
        "" to R.string.field_off,
        "nutrient" to R.string.field_nutrients,
        "co2" to R.string.field_co2,
        "light" to R.string.field_light,
        "flow" to R.string.field_flow,
    )
    private val ecosystemModes = listOf(
        Native.DEFAULT_ECOSYSTEM_MODE to R.string.simulation_simple,
        "full" to R.string.simulation_full,
    )
    private val lightingModes = listOf(
        Native.DEFAULT_LIGHTING to R.string.lighting_solar,
        "fixed" to R.string.lighting_fixed,
        "off" to R.string.lighting_off,
    )
    private val uiSizeLabels = listOf(
        R.string.ui_size_small, R.string.ui_size_normal, R.string.ui_size_large, R.string.ui_size_extra_large,
    )
    private val scaleListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (isOpen && confirmation == null &&
            (key == Native.SCALE || key == Native.PENDING_SCALE || key == Native.PENDING_PRESET)
        ) {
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
                    Native.EASY_MODE, Native.OLED, Native.RULER -> {
                        prefs.edit().putBoolean(key, value == "1").apply()
                        Native.applyLivePreference(activity, token, key)
                    }
                    DeskTankDream.KEY_TOUR, DeskTankDream.KEY_TOUR_CARD ->
                        dreamPrefs.edit().putBoolean(key, value == "1").apply()
                }
            }
            "choice" -> {
                val step = value?.toIntOrNull()
                if (step != -1 && step != 1) return
                when (key) {
                    Native.SCALE -> if (confirmation == null || confirmation is NewTank.Scale) stepScale(step)
                    ORIENTATION -> if (!television && requestedTall == null &&
                        (confirmation == null || confirmation is NewTank.Orientation)
                    ) {
                        val current = tankIsTall ?: return
                        confirmation = if (confirmation == null) NewTank.Orientation(!current) else null
                    }
                    PRESET -> stepPreset(step)
                    // The HUD only: no new tank, so it applies at once with no confirmation.
                    Native.UI_SIZE -> if (confirmation == null) {
                        val next = stepIndex(Native.uiSize(activity), step, Native.UI_SIZE_STEPS)
                        prefs.edit().putInt(Native.UI_SIZE, next).apply()
                        uiSizeStepped = true
                    }
                    Native.BACKEND -> if (confirmation == null) {
                        val next = stepIndex(backendIndex(), step, backendValues.size)
                        prefs.edit().putString(Native.BACKEND, backendValues[next]).apply()
                    }
                    Native.ECOSYSTEM_MODE -> if (confirmation == null) {
                        val next = stepIndex(ecosystemIndex(), step, ecosystemModes.size)
                        prefs.edit().putString(Native.ECOSYSTEM_MODE, ecosystemModes[next].first).apply()
                        Native.applyLivePreference(activity, token, key)
                    }
                    Native.LIGHTING -> if (confirmation == null) {
                        val next = stepIndex(lightingIndex(), step, lightingModes.size)
                        prefs.edit().putString(Native.LIGHTING, lightingModes[next].first).apply()
                        Native.applyLivePreference(activity, token, key)
                    }
                    Native.FIELD_OVERLAY -> if (confirmation == null) {
                        val next = stepIndex(fieldIndex(), step, fieldOverlays.size)
                        prefs.edit().putString(Native.FIELD_OVERLAY, fieldOverlays[next].first).apply()
                        Native.applyLivePreference(activity, token, key)
                    }
                }
            }
            "press" -> when (key) {
                NEW_TANK -> if (confirmation == null && presets.isNotEmpty()) confirmation = NewTank.Preset(0)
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
        val presetId = change?.preset?.let { presets.getOrNull(it)?.id }
        when (change) {
            is NewTank.Scale -> {
                val edit = prefs.edit().putInt(Native.PENDING_SCALE, change.value)
                if (presetId != null) edit.putString(Native.PENDING_PRESET, presetId)
                else edit.remove(Native.PENDING_PRESET)
                edit.apply()
                if (!deferScale) Native.applyPendingScale(activity, token)
            }
            is NewTank.Orientation -> {
                if (presetId == null) {
                    requestedTall = change.tall
                    changeOrientation(change.tall)
                } else {
                    Native.replaceTank(
                        activity,
                        token,
                        shape = if (change.tall) 1 else 0,
                        preset = presetId,
                        failureMessage = R.string.orientation_failed,
                    ) {
                        requestedTall = change.tall
                        refreshOrientation()
                    }
                }
            }
            is NewTank.Preset -> if (presetId != null) {
                if (deferScale) {
                    // No drawable surface here: queue it for the next Activity resume.
                    prefs.edit()
                        .putInt(Native.PENDING_SCALE, appliedScale())
                        .putString(Native.PENDING_PRESET, presetId)
                        .apply()
                } else {
                    Native.replaceTank(activity, token, preset = presetId)
                }
            }
            null -> Unit
        }
    }

    private fun update() {
        if (uiSizeStepped) {
            uiSizeStepped = false
            Native.updateSettingsWithUiSize(token, rows(), Native.uiSize(activity))
        } else {
            Native.updateSettings(token, rows())
        }
    }

    private fun appliedScale() = prefs.getInt(Native.SCALE, 0)

    private fun requestedScale() = prefs.getInt(Native.PENDING_SCALE, appliedScale())

    private fun scaleLabel(value: Int) =
        if (value == 0) activity.getString(R.string.auto) else activity.getString(R.string.scale_factor, value)

    private fun ecosystemIndex(): Int {
        val saved = prefs.getString(Native.ECOSYSTEM_MODE, Native.DEFAULT_ECOSYSTEM_MODE)
        return ecosystemModes.indexOfFirst { it.first == saved }.coerceAtLeast(0)
    }

    private fun lightingIndex() =
        lightingModes.indexOfFirst { it.first == prefs.getString(Native.LIGHTING, Native.DEFAULT_LIGHTING) }
            .coerceAtLeast(0)

    private fun backendIndex() = backendValues.indexOf(prefs.getString(Native.BACKEND, "auto")).coerceAtLeast(0)

    private fun fieldIndex(): Int {
        val saved = prefs.getString(Native.FIELD_OVERLAY, "")
        return fieldOverlays.indexOfFirst { it.first == saved }.coerceAtLeast(0)
    }

    private fun stepIndex(index: Int, step: Int, size: Int) = (index + step + size) % size

    private fun stepScale(step: Int) {
        val currentScale = confirmation as? NewTank.Scale
        val current = scaleValues.indexOf(currentScale?.value ?: requestedScale()).coerceAtLeast(0)
        val next = scaleValues[stepIndex(current, step, scaleValues.size)]
        if (next == appliedScale()) {
            // Selecting the current tank's scale cancels any queued replacement.
            confirmation = null
            prefs.edit().remove(Native.PENDING_SCALE).remove(Native.PENDING_PRESET).apply()
        } else {
            confirmation = NewTank.Scale(next, currentScale?.preset ?: -1)
        }
    }

    private fun stepPreset(step: Int) {
        if (presets.isEmpty()) return
        when (val current = confirmation) {
            is NewTank.Preset -> confirmation = current.copy(preset = stepIndex(current.preset, step, presets.size))
            is NewTank.Scale -> confirmation = current.copy(preset = stepPresetOrStarter(current.preset, step))
            // Orientation can't be queued, so deferred settings change it without a preset.
            is NewTank.Orientation -> if (!deferScale) {
                confirmation = current.copy(preset = stepPresetOrStarter(current.preset, step))
            }
            null -> Unit
        }
    }

    private fun stepPresetOrStarter(current: Int, step: Int): Int {
        val total = presets.size + 1
        return stepIndex(current + 1, step, total) - 1
    }

    private fun rows() = buildString {
        val candidate = confirmation
        if (candidate != null) {
            append("title\t").append(activity.getString(R.string.scale_confirm_title))
            when (candidate) {
                is NewTank.Scale -> row("choice", Native.SCALE, R.string.scale, scaleLabel(candidate.value))
                is NewTank.Orientation -> orientationRow(candidate.tall)
                is NewTank.Preset -> Unit
            }
            val chosen = candidate.preset.takeIf { it >= 0 }?.let(presets::getOrNull)
            row("choice", PRESET, R.string.preset, chosen?.name ?: activity.getString(R.string.preset_starter))
            if (chosen != null) row("text", "preset_desc", chosen.description)
            row("text", "scale_warning", R.string.scale_confirm)
            row("button", "start", R.string.start_new_tank)
            row("button", "cancel", android.R.string.cancel)
            return@buildString
        }

        append("title\t").append(activity.getString(R.string.settings))
        row("choice", Native.SCALE, R.string.scale, scaleLabel(requestedScale()))
        if (prefs.contains(Native.PENDING_SCALE)) row("text", "scale_pending", R.string.scale_pending)
        row("choice", Native.UI_SIZE, R.string.ui_size, activity.getString(uiSizeLabels[Native.uiSize(activity)]))
        if (!television) tankIsTall?.let { orientationRow(it) }
        if (presets.isNotEmpty()) row("button", NEW_TANK, R.string.new_tank)
        row("choice", Native.BACKEND, R.string.backend, activity.getString(backendLabels[backendIndex()]))
        row("text", "backend_restart", R.string.backend_restart)
        toggle(Native.EASY_MODE, R.string.easy_mode, prefs, false)
        row("choice", Native.ECOSYSTEM_MODE, R.string.simulation, activity.getString(ecosystemModes[ecosystemIndex()].second))
        row("text", "simulation_note", R.string.simulation_note)
        row("choice", Native.LIGHTING, R.string.lighting, activity.getString(lightingModes[lightingIndex()].second))
        toggle(Native.OLED, R.string.oled_mode, prefs, false)
        row("heading", "screensaver", R.string.screensaver)
        toggle(DeskTankDream.KEY_TOUR, R.string.screensaver_tour, dreamPrefs, true)
        toggle(DeskTankDream.KEY_TOUR_CARD, R.string.screensaver_tour_card, dreamPrefs, false)
        screensaverRows()
        row("heading", "debug", R.string.debug)
        row("choice", Native.FIELD_OVERLAY, R.string.field_overlay, activity.getString(fieldOverlays[fieldIndex()].second))
        toggle(Native.RULER, R.string.ruler_overlay, prefs, false)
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
        const val NEW_TANK = "new_tank"
        const val ORIENTATION = "orientation"
        const val PRESET = "preset"
        const val SCREENSAVER_COMPONENTS = "screensaver_components"
        const val SCREENSAVER_ENABLED = "screensaver_enabled"
    }
}
