package io.github.robhannan.desktank

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.util.TypedValue
import android.view.KeyEvent
import android.widget.Button
import android.widget.CheckedTextView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import kotlin.math.roundToInt

internal fun Context.dp(value: Int): Int = (value * resources.displayMetrics.density).roundToInt()

internal fun Activity.tankMenu(onSelect: (Int) -> Unit, onSettings: () -> Unit): AlertDialog {
    val palette = Native.palette()
    val active = Native.selected()
    val focusBackground = TypedValue()
    theme.resolveAttribute(android.R.attr.selectableItemBackground, focusBackground, true)

    val panel = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    val dialog = AlertDialog.Builder(this)
        .setTitle(R.string.tank_tools)
        .setView(panel)
        .create()
    val settings = Button(this).apply {
        setText(R.string.settings)
        isAllCaps = false
        setOnClickListener {
            dialog.dismiss()
            onSettings()
        }
    }
    val tools = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    val scroll = ScrollView(this).apply { addView(tools) }
    palette.getOrNull(active)?.let {
        panel.addView(TextView(this).apply {
            text = getString(R.string.active_tool, it.substringBefore('\t'))
            setPaddingRelative(dp(24), 0, dp(24), 0)
        })
    }
    panel.addView(settings, LinearLayout.LayoutParams(-1, -2).apply {
        marginStart = dp(16)
        marginEnd = dp(16)
    })
    panel.addView(scroll, LinearLayout.LayoutParams(-1, -2, 1f))

    var group: String? = null
    palette.forEachIndexed { index, entry ->
        val (label, path, colour, description) = entry.split('\t', limit = 4)
        if (path != group) {
            group = path
            tools.addView(TextView(this).apply {
                text = path.split('/').joinToString(" / ") { it.replaceFirstChar(Char::titlecase) }
                setTextAppearance(android.R.style.TextAppearance_Material_Small)
                setPaddingRelative(dp(20), dp(12), dp(20), dp(4))
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) isAccessibilityHeading = true
            })
        }
        val row = layoutInflater.inflate(
            android.R.layout.simple_list_item_single_choice, tools, false,
        ) as CheckedTextView
        row.apply {
            text = label
            isChecked = index == active
            isFocusable = true
            setBackgroundResource(focusBackground.resourceId)
            compoundDrawablePadding = dp(12)
            if (colour.isNotEmpty()) {
                val swatch = GradientDrawable().apply {
                    setColor(Color.parseColor(colour))
                    setStroke(dp(1), 0x55FFFFFF)
                    cornerRadius = dp(2).toFloat()
                    setBounds(0, 0, dp(16), dp(16))
                }
                setCompoundDrawablesRelative(swatch, null, null, null)
            }
            tooltipText = description.takeIf(String::isNotEmpty)
            setOnClickListener {
                onSelect(index)
                dialog.dismiss()
            }
        }
        tools.addView(row)
    }
    settings.requestFocus()
    dialog.setOnKeyListener { _, keyCode, event ->
        if (keyCode != KeyEvent.KEYCODE_MENU) return@setOnKeyListener false
        if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) dialog.dismiss()
        true
    }
    return dialog
}
