package io.github.robhannan.desktank

import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import android.widget.Toast
import java.util.concurrent.atomic.AtomicLong
import java.util.function.Consumer
import java.util.function.IntConsumer

/**
 * JNI bridge to the shared Rust render thread and tank (SPEC §3.6).
 * Both hosts use the same counter so the newest drawable instance wins.
 */
internal object Native {
    init {
        System.loadLibrary("desktank_android")
    }

    data class Preset(val id: String, val name: String, val description: String)

    private val tokens = AtomicLong()
    private var initialized = false
    private var replacingTank = false

    private const val PREFS = "desktank"
    const val BACKEND = "backend"
    const val SCALE = "scale"
    const val PENDING_SCALE = "pending_scale"
    const val PENDING_PRESET = "pending_preset"
    const val EASY_MODE = "easy_mode"
    const val ECOSYSTEM_MODE = "ecosystem_mode"
    const val DEFAULT_ECOSYSTEM_MODE = "simple"
    const val OLED = "oled"
    const val LIGHTING = "lighting"
    const val DEFAULT_LIGHTING = "solar"
    const val FIELD_OVERLAY = "field_overlay"
    const val RULER = "ruler"
    /** The HUD's UI size step: 0 small, 1 normal (the default), 2 large, 3 extra large. */
    const val UI_SIZE = "ui_size"
    const val UI_SIZE_NORMAL = 1
    const val UI_SIZE_STEPS = 4
    /** The tool in hand, as Rust names it (`kind:name`); none saved means the platform default. */
    const val TOOL = "tool"
    /** The brush radius in cells, shared by every tool that paints; none saved means Rust's default. */
    const val BRUSH_RADIUS = "brush_radius"

    val presets: List<Preset> by lazy {
        tankPresets().lineSequence().mapNotNull { line ->
            val parts = line.split('\t', limit = 3)
            if (parts.size == 3) Preset(parts[0], parts[1], parts[2]) else null
        }.toList()
    }

    fun nextToken(): Long = tokens.incrementAndGet()

    fun preferences(context: Context): SharedPreferences =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** Called on the main thread. Backend changes take effect on the next app process start. */
    @Synchronized
    fun initialize(context: Context) {
        if (!initialized) {
            val television = context.packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)
            val prefs = preferences(context)
            init(
                context.filesDir.absolutePath,
                television,
                SystemClock.uptimeMillis(),
                prefs.getString(BACKEND, "auto"),
                prefs.getInt(SCALE, 0),
            )
            initialized = true
        }
    }

    /**
     * Passes the saved OLED-mode flag to Rust. The launcher also accepts a
     * boolean `--ez oled` extra for adb and stores it in the shared preferences.
     * A mistyped extra reads back as both defaults and leaves the flag alone.
     */
    fun applyOled(context: Context, id: Long, intent: Intent? = null) {
        val prefs = preferences(context)
        if (intent != null && intent.hasExtra(OLED)) {
            val value = intent.getBooleanExtra(OLED, false)
            if (value == intent.getBooleanExtra(OLED, true)) {
                prefs.edit().putBoolean(OLED, value).apply()
            }
        }
        setOled(id, prefs.getBoolean(OLED, false))
    }

    /** Sends the saved lighting mode to the shared render thread. */
    fun applyLighting(context: Context, id: Long) {
        setLighting(id, preferences(context).getString(LIGHTING, DEFAULT_LIGHTING) ?: DEFAULT_LIGHTING)
    }

    /** The saved UI size step; anything out of range reads as normal. */
    fun uiSize(context: Context): Int =
        preferences(context).getInt(UI_SIZE, UI_SIZE_NORMAL).takeIf { it in 0 until UI_SIZE_STEPS } ?: UI_SIZE_NORMAL

    /** Passes the saved UI size to Rust, which redraws the HUD once if it changed. */
    fun applyUiSize(context: Context, id: Long) {
        setUiSize(id, uiSize(context))
    }

    /** Passes the saved tool to Rust, which falls back to its default if there is none. */
    fun applyTool(context: Context, id: Long) {
        val prefs = preferences(context)
        setTool(id, prefs.getString(TOOL, null))
        // Rust holds it to the brush's limits, so a stale value can't break it.
        setBrushRadius(id, if (prefs.contains(BRUSH_RADIUS)) prefs.getInt(BRUSH_RADIUS, -1) else -1)
    }

    fun saveBrushRadius(context: Context, radius: Int) {
        preferences(context).edit().putInt(BRUSH_RADIUS, radius).apply()
    }

    fun saveTool(context: Context, spec: String) {
        preferences(context).edit().putString(TOOL, spec).apply()
    }

    fun applyEasyMode(context: Context, id: Long) {
        setEasyMode(id, preferences(context).getBoolean(EASY_MODE, false))
    }

    fun applyEcosystemMode(context: Context, id: Long) {
        val mode = preferences(context).getString(ECOSYSTEM_MODE, DEFAULT_ECOSYSTEM_MODE)
        setEcosystemMode(id, mode ?: DEFAULT_ECOSYSTEM_MODE)
    }

    fun applyDebugOverlays(context: Context, id: Long) {
        val prefs = preferences(context)
        setDebugOverlays(id, prefs.getString(FIELD_OVERLAY, "").orEmpty(), prefs.getBoolean(RULER, false))
    }

    /** Debug overlays apply to the Activity. The other live preferences are shared by all hosts. */
    fun applyLivePreference(context: Context, id: Long, key: String) {
        if (!initialized) return
        when (key) {
            OLED -> applyOled(context, 0)
            LIGHTING -> applyLighting(context, 0)
            UI_SIZE -> applyUiSize(context, 0)
            EASY_MODE -> applyEasyMode(context, 0)
            ECOSYSTEM_MODE -> applyEcosystemMode(context, 0)
            FIELD_OVERLAY, RULER -> applyDebugOverlays(context, id)
        }
    }

    /** A drawable host supplies the grid size. Commit the scale once Rust has saved the new tank. */
    fun applyPendingScale(context: Context, id: Long) {
        val prefs = preferences(context)
        val scale = prefs.getInt(PENDING_SCALE, -1)
        if (scale < 0 || replacingTank) return
        val preset = prefs.getString(PENDING_PRESET, null)
        replacingTank = true
        val app = context.applicationContext
        val main = Handler(Looper.getMainLooper())
        newTank(id, scale, -1, preset, IntConsumer { result ->
            main.post {
                replacingTank = false
                val pending = prefs.getInt(PENDING_SCALE, -1)
                val pendingPreset = prefs.getString(PENDING_PRESET, null)
                val edit = prefs.edit()
                if (pending == scale && pendingPreset == preset) {
                    edit.remove(PENDING_SCALE).remove(PENDING_PRESET)
                }
                if (result == 1) {
                    edit.putInt(SCALE, scale)
                } else {
                    Toast.makeText(app, R.string.scale_failed, Toast.LENGTH_LONG).show()
                }
                edit.apply()
                if (pending != scale || pendingPreset != preset) applyPendingScale(app, id)
            }
        })
    }

    /** Replace the live tank immediately with [preset], keeping prior state on refusal. */
    fun replaceTank(
        context: Context,
        id: Long,
        shape: Int = -1,
        preset: String,
        failureMessage: Int = R.string.new_tank_failed,
        onReplaced: () -> Unit = {},
    ) {
        if (replacingTank) {
            Toast.makeText(context.applicationContext, R.string.new_tank_busy, Toast.LENGTH_LONG).show()
            return
        }
        replacingTank = true
        val app = context.applicationContext
        val main = Handler(Looper.getMainLooper())
        newTank(id, -1, shape, preset, IntConsumer { result ->
            main.post {
                replacingTank = false
                if (result == 1) {
                    onReplaced()
                } else {
                    Toast.makeText(app, failureMessage, Toast.LENGTH_LONG).show()
                }
                applyPendingScale(app, id)
            }
        })
    }

    @JvmStatic private external fun setLighting(id: Long, name: String)
    @JvmStatic private external fun setEcosystemMode(id: Long, name: String)

    @JvmStatic private external fun setOled(id: Long, enabled: Boolean)

    @JvmStatic private external fun setUiSize(id: Long, size: Int)

    /** [base] stepped to UI size [size] by the rule Rust draws the HUD with. */
    @JvmStatic external fun uiScale(size: Int, base: Int): Int

    @JvmStatic private external fun init(
        path: String,
        television: Boolean,
        uptimeMs: Long,
        backend: String?,
        scale: Int,
    )

    @JvmStatic private external fun setEasyMode(id: Long, enabled: Boolean)

    @JvmStatic private external fun setDebugOverlays(id: Long, field: String, ruler: Boolean)

    @JvmStatic private external fun setTool(id: Long, spec: String?)

    @JvmStatic private external fun setBrushRadius(id: Long, radius: Int)

    /** The badge beside the menu button was tapped: select no tool. */
    @JvmStatic external fun putToolDown(id: Long)

    @JvmStatic private external fun tankPresets(): String

    /**
     * Scale is -1 to keep the current scale, 0 for auto, or even from 2 to 8.
     * Shape is -1 to keep the current shape, 0 for wide, or 1 for tall (phones only).
     * Preset is a Rust TankPreset id, or null for the stocked starter when changing scale.
     * Waits for a usable surface if needed. [resolved] runs on the render thread with 1 if
     * replaced or 0 if refused.
     */
    @JvmStatic private external fun newTank(
        id: Long,
        scale: Int,
        shape: Int,
        preset: String?,
        resolved: IntConsumer,
    )

    /** Returns the last published shape and reports the resolved shape from the render thread. */
    @JvmStatic external fun tankIsTall(id: Long, requested: String?, resolved: IntConsumer): Boolean

    @JvmStatic external fun surfaceCreated(id: Long, surface: Surface)

    @JvmStatic external fun surfaceChanged(id: Long, width: Int, height: Int)
    @JvmStatic external fun hudInsets(id: Long, left: Int, top: Int, right: Int, bottom: Int)

    /**
     * The margins where the system takes swipes (its back, home and recents gestures), in
     * surface pixels, at [density] pixels per dp. Rust uses them to hold edge-starting strokes
     * and keeps a bottom band at least 32 dp tall while the system takes swipes there.
     */
    @JvmStatic external fun gestureInsets(id: Long, left: Int, top: Int, right: Int, bottom: Int, density: Float)

    /** The Activity is destroyed: Rust drops that token's gesture margins. */
    @JvmStatic external fun forgetGestureInsets(id: Long)

    /** Returns once Rust has let go of the surface. */
    @JvmStatic external fun surfaceDestroyed(id: Long)

    /**
     * From onResume for the Activity and onDreamingStarted for the Dream.
     * [tour] and [tourCard] are the Dream's camera-tour preferences (D29);
     * the Activity passes false for both and Rust ignores them.
     */
    @JvmStatic external fun started(id: Long, app: Boolean, tour: Boolean, tourCard: Boolean)

    @JvmStatic external fun stopped(id: Long)

    @JvmStatic external fun multiWindowMode(id: Long, enabled: Boolean)

    /**
     * Register after [started]. Events come from the render thread and UI handlers must post
     * to the main thread. Records are `toggle\tkey\t0|1`, `choice\tkey\t-1|1`, `press\tkey`
     * or `closed` (Back or an outside tap). Null or [stopped] clears the listener.
     */
    @JvmStatic external fun setSettingsListener(id: Long, listener: Consumer<String>?)

    /**
     * Start a fresh window for a running Activity. The first line is `title\tTitle`, followed
     * by one row per line: `heading|button|text\tkey\tlabel`, `toggle\tkey\tlabel\t0|1`,
     * or `choice\tkey\tlabel\tvalue`. Keys are unique and nonempty. Fields are literal
     * text without tabs or newlines. A malformed spec is ignored.
     */
    @JvmStatic external fun openSettings(id: Long, rowsSpec: String)

    /** Replace the rows and keep focus by key. Pass updated values after handling an event. */
    @JvmStatic external fun updateSettings(id: Long, rowsSpec: String)

    /** [updateSettings] and the saved UI size ([applyUiSize]) in one command, so one frame draws both. */
    @JvmStatic external fun updateSettingsWithUiSize(id: Long, rowsSpec: String, size: Int)


    /** True if the open window owns this Android key-down event. */
    @JvmStatic external fun settingsKey(id: Long, keyCode: Int): Boolean

    /**
     * Show the tank-tools palette over the tank. [density] is the display's pixels per dp,
     * which sizes its slots. Touches while it is open go to it, not the tank.
     */
    @JvmStatic external fun openPalette(id: Long, density: Float)

    /** True if the open palette owns this Android key-down event. */
    @JvmStatic external fun paletteKey(id: Long, keyCode: Int): Boolean

    /**
     * Register after [started]. Events come from the render thread: `closed` (Back, a tap
     * outside it, or a picked tool) or `settings` (its Settings slot). Rust has already
     * closed the palette. It also reports `pinned` and `unpinned` for the inspect card, and
     * `tool\tspec\tface\tchosen`: the tool in hand (see [TOOL]), its 16×16 face as 768 hex
     * digits of RGB (empty for no tool), and whether it was just picked, so it is saved. It
     * reports `brush\tradius` when a pinch or the size row changes the brush (see [BRUSH_RADIUS]),
     * which the palette saves. Null or
     * [stopped] clears the listener.
     */
    @JvmStatic external fun setPaletteListener(id: Long, listener: Consumer<String>?)

    /**
     * Back with an inspect card pinned: removes it. The palette listener reports `pinned` and
     * `unpinned` as the card goes up or away, so Back is taken only while one is up.
     */
    @JvmStatic external fun dismissInspect(id: Long)

    /**
     * How long Rust holds a stroke back after the first finger lands (`COMMIT_DELAY` in
     * `touch.rs`), so the system can claim the swipe with `ACTION_CANCEL` first.
     */
    const val TOUCH_HOLD_MS = 100L

    /** The longer hold for system-gesture edges (Rust's EDGE_COMMIT_DELAY). */
    const val TOUCH_EDGE_HOLD_MS = 180L

    /**
     * A [touch] action that isn't a pointer: the hold has passed. Posted on the UI thread at the
     * first finger's down time plus [TOUCH_HOLD_MS] and [TOUCH_EDGE_HOLD_MS], so each tick
     * reaches Rust after every input event delivered before it.
     */
    const val TOUCH_HOLD_TICK = 100

    /**
     * One pointer sample in surface pixels and milliseconds since boot (uptime), or a
     * [TOUCH_HOLD_TICK].
     */
    @JvmStatic external fun touch(
        id: Long,
        action: Int,
        pointerId: Int,
        x: Float,
        y: Float,
        eventTimeMs: Long,
        density: Float,
    )
}
