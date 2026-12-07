package io.github.robhannan.desktank

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast

/** Used both by the in-app menu and by the system's Dream picker. */
class SettingsActivity : Activity() {
    private val prefs by lazy { Native.preferences(this) }
    private val dreamPrefs by lazy { getSharedPreferences(DeskTankDream.PREFS, Context.MODE_PRIVATE) }
    private val television by lazy { packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK) }
    private val dream by lazy { ComponentName(this, DeskTankDream::class.java) }
    private val picker = Intent(Settings.ACTION_DREAM_SETTINGS)
    private lateinit var scale: Button
    private lateinit var scalePending: TextView
    private lateinit var backend: Button
    private lateinit var screensaverStatus: TextView
    private lateinit var openPicker: Button
    private lateinit var setScreensaver: Button
    private lateinit var grantHelp: LinearLayout
    private lateinit var unavailable: TextView

    private val scaleValues = listOf(0, 2, 4, 6, 8)
    private val backendValues = listOf("auto", "vulkan", "gl")
    private val backendLabels by lazy {
        arrayOf(getString(R.string.auto), getString(R.string.vulkan), getString(R.string.opengl_es))
    }
    private val prefListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == Native.PENDING_SCALE || key == Native.SCALE) refreshScale()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(24), dp(16), dp(24), dp(24))
        }
        content.addView(heading(R.string.settings))
        scale = button(::chooseScale).also { content.addView(it) }
        scalePending = text(R.string.scale_pending).also { content.addView(it) }
        backend = button(::chooseBackend).also { content.addView(it) }
        content.addView(text(R.string.backend_restart))
        content.addView(toggle(R.string.easy_mode, prefs, Native.EASY_MODE, false) {
            Native.applyLivePreference(this, Native.EASY_MODE)
        })
        content.addView(toggle(R.string.oled_mode, prefs, Native.OLED, false) {
            Native.applyLivePreference(this, Native.OLED)
        })
        val saverHeading = heading(R.string.screensaver).apply {
            setPadding(0, dp(20), 0, dp(8))
        }
        content.addView(saverHeading)
        content.addView(toggle(R.string.screensaver_tour, dreamPrefs, DeskTankDream.KEY_TOUR, true))
        content.addView(toggle(R.string.screensaver_tour_card, dreamPrefs, DeskTankDream.KEY_TOUR_CARD, false))
        screensaverStatus = TextView(this).also { content.addView(it) }
        openPicker = button(::openSystemPicker, R.string.screensaver_picker).also { content.addView(it) }
        setScreensaver = button(::useDeskTank, R.string.screensaver_use_desktank).also { content.addView(it) }
        grantHelp = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(text(R.string.screensaver_grant))
            addView(TextView(this@SettingsActivity).apply {
                typeface = Typeface.MONOSPACE
                text = getString(R.string.screensaver_grant_command, packageName)
            })
        }.also { content.addView(it) }
        unavailable = text(R.string.screensaver_unavailable).also { content.addView(it) }

        val scroll = ScrollView(this).apply {
            // On wide screens, center the settings column inside the TV safe area.
            val width = minOf(dp(600), dp(resources.configuration.screenWidthDp))
            addView(content, FrameLayout.LayoutParams(width, -2, Gravity.CENTER_HORIZONTAL))
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            // API 35+ can lay this activity out edge to edge.
            scroll.setOnApplyWindowInsetsListener { view, insets ->
                val safe = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
                insets
            }
        }
        setContentView(scroll)
        if (television) scale.requestFocus()
        prefs.registerOnSharedPreferenceChangeListener(prefListener)
    }

    override fun onResume() {
        super.onResume()
        refreshScale()
        refreshBackend()
        refreshScreensaver()
    }

    override fun onDestroy() {
        prefs.unregisterOnSharedPreferenceChangeListener(prefListener)
        super.onDestroy()
    }

    private fun refreshScale() {
        scale.text = getString(R.string.scale_value, scaleLabel(requestedScale()))
        scalePending.visibility = if (prefs.contains(Native.PENDING_SCALE)) View.VISIBLE else View.GONE
    }

    private fun requestedScale(): Int =
        prefs.getInt(Native.PENDING_SCALE, prefs.getInt(Native.SCALE, 0))

    private fun scaleLabel(value: Int): String =
        if (value == 0) getString(R.string.auto) else getString(R.string.scale_factor, value)

    private fun chooseScale() {
        val selected = requestedScale()
        AlertDialog.Builder(this)
            .setTitle(R.string.scale)
            .setSingleChoiceItems(scaleValues.map(::scaleLabel).toTypedArray(), scaleValues.indexOf(selected)) { dialog, index ->
                dialog.dismiss()
                val value = scaleValues[index]
                when {
                    value == selected -> Unit
                    // Back to the tank's own scale: drop the pending change, no new tank.
                    value == prefs.getInt(Native.SCALE, 0) -> prefs.edit().remove(Native.PENDING_SCALE).apply()
                    else -> confirmScale(value)
                }
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun confirmScale(value: Int) {
        AlertDialog.Builder(this)
            .setTitle(R.string.scale_confirm_title)
            .setMessage(R.string.scale_confirm)
            .setPositiveButton(R.string.start_new_tank) { _, _ ->
                prefs.edit().putInt(Native.PENDING_SCALE, value).apply()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun backendIndex(): Int =
        backendValues.indexOf(prefs.getString(Native.BACKEND, "auto")).coerceAtLeast(0)

    private fun refreshBackend() {
        backend.text = getString(R.string.backend_value, backendLabels[backendIndex()])
    }

    private fun chooseBackend() {
        AlertDialog.Builder(this)
            .setTitle(R.string.backend)
            .setSingleChoiceItems(backendLabels, backendIndex()) { dialog, index ->
                prefs.edit().putString(Native.BACKEND, backendValues[index]).apply()
                refreshBackend()
                dialog.dismiss()
            }
            .setNegativeButton(android.R.string.cancel, null)
            .show()
    }

    private fun refreshScreensaver() {
        val selected = Settings.Secure.getString(contentResolver, SCREENSAVER_COMPONENTS)
            .orEmpty().split(',').any { ComponentName.unflattenFromString(it) == dream }
        screensaverStatus.setText(if (selected) R.string.screensaver_selected else R.string.screensaver_not_selected)
        val hasPicker = picker.resolveActivity(packageManager) != null
        val canWrite = checkSelfPermission(Manifest.permission.WRITE_SECURE_SETTINGS) ==
            PackageManager.PERMISSION_GRANTED
        openPicker.visibility = if (hasPicker) View.VISIBLE else View.GONE
        setScreensaver.visibility = if (television && !hasPicker && canWrite) View.VISIBLE else View.GONE
        grantHelp.visibility = if (television && !hasPicker && !canWrite) View.VISIBLE else View.GONE
        unavailable.visibility = if (!television && !hasPicker) View.VISIBLE else View.GONE
    }

    private fun openSystemPicker() {
        try {
            startActivity(picker)
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, R.string.screensaver_unavailable, Toast.LENGTH_LONG).show()
            refreshScreensaver()
        }
    }

    private fun useDeskTank() {
        val saved = try {
            Settings.Secure.putString(contentResolver, SCREENSAVER_COMPONENTS, dream.flattenToShortString()) &&
                Settings.Secure.putInt(contentResolver, SCREENSAVER_ENABLED, 1)
        } catch (_: SecurityException) {
            false
        }
        refreshScreensaver()
        if (!saved) Toast.makeText(this, R.string.screensaver_set_failed, Toast.LENGTH_LONG).show()
    }

    private fun text(label: Int) = TextView(this).apply { setText(label) }

    private fun heading(label: Int) = text(label).apply {
        setTextAppearance(android.R.style.TextAppearance_Material_Large)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) isAccessibilityHeading = true
    }

    private fun button(action: () -> Unit, label: Int? = null) = Button(this).apply {
        if (label != null) setText(label)
        isAllCaps = false
        setOnClickListener { action() }
    }

    private fun toggle(
        label: Int,
        preferences: SharedPreferences,
        key: String,
        default: Boolean,
        changed: () -> Unit = {},
    ) = Switch(this).apply {
        setText(label)
        isFocusable = true
        minimumHeight = dp(48)
        val background = TypedValue()
        theme.resolveAttribute(android.R.attr.selectableItemBackground, background, true)
        setBackgroundResource(background.resourceId)
        isChecked = preferences.getBoolean(key, default)
        setOnCheckedChangeListener { _, checked ->
            preferences.edit().putBoolean(key, checked).apply()
            changed()
        }
    }

    private companion object {
        const val SCREENSAVER_COMPONENTS = "screensaver_components"
        const val SCREENSAVER_ENABLED = "screensaver_enabled"
    }
}
