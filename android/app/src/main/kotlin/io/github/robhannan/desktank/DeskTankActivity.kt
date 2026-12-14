package io.github.robhannan.desktank

import android.app.Activity
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import java.util.function.IntConsumer

/** The launcher host for the shared tank. Rust handles all touch gestures. */
class DeskTankActivity : Activity(), SurfaceHolder.Callback {
    private val token = Native.nextToken()
    private val television by lazy { packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK) }
    private var orientationRequest = 0
    private var safeArea = SafeArea()
    private var gestureArea = SafeArea()
    private data class SafeArea(val left: Int = 0, val top: Int = 0, val right: Int = 0, val bottom: Int = 0)
    private lateinit var menuButton: ImageButton
    private lateinit var menuPosition: FrameLayout.LayoutParams
    private lateinit var toolBadge: ImageButton
    private lateinit var badgePosition: FrameLayout.LayoutParams
    /** The tool in hand as a 16×16 face, or null for no tool (the badge is hidden). */
    private var toolFace: IntArray? = null
    private var cutoutTop = 0
    private var cutoutEnd = 0
    private val settings by lazy {
        TankSettings(
            this,
            token,
            television,
            ::modalChanged,
            ::changeTankOrientation,
            ::refreshTankOrientation,
        )
    }
    private val palette by lazy {
        TankPalette(this, token, ::modalChanged, ::openSettings, ::inspectChanged, ::toolChanged)
    }
    private val modalBack by lazy { OnBackInvokedCallback { back() } }
    private var modalBackRegistered = false
    private var inspectPinned = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Native.initialize(this)
        // A restore or a relaunch from Recents replays the task's first intent;
        // only a fresh launch may apply its extras.
        val fresh = savedInstanceState == null &&
            (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0
        val freshIntent = intent.takeIf { fresh }
        Native.applyOled(this, token, freshIntent)
        Native.applyLighting(this, token)
        Native.applyUiSize(this, token)
        Native.applyEasyMode(this, token)
        Native.applyEcosystemMode(this, token)
        Native.applyTool(this, token)
        requestedOrientation = requestTankOrientation(freshIntent?.getStringExtra("tank_shape"))
        allowCutout()
        attachTankView()
        if (savedInstanceState?.getBoolean(OPEN_SETTINGS) == true ||
            freshIntent?.getBooleanExtra(OPEN_SETTINGS, false) == true
        ) {
            val deferScale = savedInstanceState?.getBoolean(DEFER_SCALE)
                ?: freshIntent?.getBooleanExtra(DEFER_SCALE, false) ?: false
            settings.open(deferScale)
        }
        enterImmersiveMode()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(OPEN_SETTINGS, settings.isOpen)
        outState.putBoolean(DEFER_SCALE, settings.deferScale)
    }

    private fun attachTankView() {
        val tank = SurfaceView(this).apply {
            holder.addCallback(this@DeskTankActivity)
            // Give the callback coordinates relative to the surface view.
            setOnTouchListener { _, event -> handleTouch(event) }
        }
        // Pixel art at a whole scale: no padding, background or scaling to blur it.
        val button = ImageButton(this).apply {
            background = null
            setPadding(0, 0, 0, 0)
            scaleType = ImageView.ScaleType.CENTER
            contentDescription = getString(R.string.tank_menu)
            tooltipText = contentDescription
            setOnClickListener { openMenu() }
            visibility = if (settings.isOpen || palette.isOpen) View.INVISIBLE else View.VISIBLE
        }
        menuButton = button
        val position = FrameLayout.LayoutParams(0, 0, Gravity.TOP or Gravity.END)
        menuPosition = position
        // The tool in hand, beside the menu button; a tap puts it down.
        val badge = ImageButton(this).apply {
            background = null
            setPadding(0, 0, 0, 0)
            scaleType = ImageView.ScaleType.CENTER
            contentDescription = getString(R.string.put_tool_down)
            tooltipText = contentDescription
            // A remote's OK opens the menu, not this.
            isFocusable = false
            setOnClickListener { Native.putToolDown(token) }
        }
        toolBadge = badge
        val badgeLayout = FrameLayout.LayoutParams(0, 0, Gravity.TOP or Gravity.END)
        badgePosition = badgeLayout
        refreshMenuButton()
        setContentView(FrameLayout(this).apply {
            addView(tank, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
            addView(button, position)
            addView(badge, badgeLayout)
            setOnApplyWindowInsetsListener { view, insets ->
                val safe = readSafeArea(insets)
                val end = if (view.layoutDirection == View.LAYOUT_DIRECTION_RTL) safe.left else safe.right
                if (cutoutTop != safe.top || cutoutEnd != end) {
                    cutoutTop = safe.top
                    cutoutEnd = end
                    refreshMenuButton()
                }
                val gestures = readGestureInsets(insets)
                if (safeArea != safe || gestureArea != gestures) {
                    safeArea = safe
                    gestureArea = gestures
                    sendSafeArea()
                }
                insets
            }
            requestApplyInsets()
        })
    }

    /** Draws the menu button at the saved UI size, like the HUD's palette. */
    private fun refreshMenuButton() {
        val icon = menuIcon(Native.uiSize(this))
        menuButton.setImageBitmap(icon)
        // At least a 48 dp touch target; the art stays centred at its whole-pixel scale.
        val buttonSize = maxOf(icon.width, dp(48))
        val margin = dp(if (television) 32 else 12)
        menuPosition.width = buttonSize
        menuPosition.height = buttonSize
        menuPosition.topMargin = margin + cutoutTop
        menuPosition.marginEnd = margin + cutoutEnd
        menuButton.layoutParams = menuPosition
        refreshToolBadge(buttonSize, margin)
    }

    /** Draws the tool in hand just inside the menu button, or hides it for no tool. */
    private fun refreshToolBadge(buttonSize: Int = menuPosition.width, margin: Int = menuPosition.marginEnd - cutoutEnd) {
        val face = toolFace
        if (face == null) {
            toolBadge.setImageDrawable(null)
        } else {
            val icon = toolIcon(face, Native.uiSize(this))
            toolBadge.setImageBitmap(icon)
            val size = maxOf(icon.width, dp(48))
            badgePosition.width = size
            badgePosition.height = size
            badgePosition.topMargin = menuPosition.topMargin
            badgePosition.marginEnd = margin + cutoutEnd + buttonSize + dp(4)
            toolBadge.layoutParams = badgePosition
        }
        toolBadge.visibility = if (face == null || settings.isOpen || palette.isOpen) View.INVISIBLE else View.VISIBLE
    }

    /** Rust says which tool is in hand (the palette saves a chosen one itself). */
    private fun toolChanged(face: IntArray?) {
        toolFace = face
        if (::toolBadge.isInitialized) refreshToolBadge()
    }

    private fun allowCutout() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                } else {
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                }
            }
        }
    }

    private fun readSafeArea(insets: WindowInsets): SafeArea {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val safe = insets.getInsets(WindowInsets.Type.displayCutout() or WindowInsets.Type.systemBars())
            return SafeArea(safe.left, safe.top, safe.right, safe.bottom)
        }
        // In legacy immersive mode LAYOUT_STABLE reserves bar space even while the bars are hidden.
        val cutout = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) insets.displayCutout else null
        return SafeArea(
            cutout?.safeInsetLeft ?: 0,
            cutout?.safeInsetTop ?: 0,
            cutout?.safeInsetRight ?: 0,
            cutout?.safeInsetBottom ?: 0,
        )
    }

    /**
     * The margins where the system takes swipes (its back gesture and the home bar's swipes,
     * mandatory ones included). Rust gives Android longer to claim swipes that start here
     * and widens a thin bottom band.
     */
    @Suppress("DEPRECATION") // systemGestureInsets and mandatorySystemGestureInsets on API 29
    private fun readGestureInsets(insets: WindowInsets): SafeArea = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.R -> insets.getInsets(
            WindowInsets.Type.systemGestures() or WindowInsets.Type.mandatorySystemGestures(),
        ).let { SafeArea(it.left, it.top, it.right, it.bottom) }
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q -> {
            val system = insets.systemGestureInsets
            val mandatory = insets.mandatorySystemGestureInsets
            SafeArea(
                maxOf(system.left, mandatory.left),
                maxOf(system.top, mandatory.top),
                maxOf(system.right, mandatory.right),
                maxOf(system.bottom, mandatory.bottom),
            )
        }
        else -> SafeArea()
    }

    private fun sendSafeArea() {
        with(safeArea) { Native.hudInsets(token, left, top, right, bottom) }
        with(gestureArea) {
            Native.gestureInsets(token, left, top, right, bottom, resources.displayMetrics.density)
        }
    }

    private fun openMenu() {
        if (!palette.isOpen && !settings.isOpen) palette.open()
    }

    private fun openSettings() {
        settings.open()
    }

    /** The palette or settings window opened or closed: hide the button, and take Back while one is up. */
    private fun modalChanged(@Suppress("UNUSED_PARAMETER") open: Boolean) {
        val modal = settings.isOpen || palette.isOpen
        // The UI size may have changed in Settings while the button was hidden.
        if (!modal) refreshMenuButton()
        menuButton.visibility = if (modal) View.INVISIBLE else View.VISIBLE
        refreshToolBadge()
        updateBack()
    }

    /** An inspect card went up or away in the tank: Back dismisses it while it is up. */
    private fun inspectChanged(pinned: Boolean) {
        inspectPinned = pinned
        updateBack()
    }

    private fun takesBack() = settings.isOpen || palette.isOpen || inspectPinned

    private fun updateBack() {
        val wanted = takesBack()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && wanted != modalBackRegistered) {
            modalBackRegistered = wanted
            if (wanted) {
                onBackInvokedDispatcher.registerOnBackInvokedCallback(
                    OnBackInvokedDispatcher.PRIORITY_DEFAULT, modalBack,
                )
            } else {
                onBackInvokedDispatcher.unregisterOnBackInvokedCallback(modalBack)
            }
        }
    }

    private fun back() {
        when {
            settings.isOpen -> settings.key(KeyEvent.KEYCODE_BACK)
            palette.isOpen -> palette.key(KeyEvent.KEYCODE_BACK)
            else -> Native.dismissInspect(token)
        }
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION") // Gesture and system Back on API 26–32
    override fun onBackPressed() {
        if (takesBack()) back() else super.onBackPressed()
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val keyCode = event.keyCode
        if (settings.isOpen && (keyCode in SETTINGS_KEYS || keyCode == KeyEvent.KEYCODE_MENU)) {
            if (event.action == KeyEvent.ACTION_UP && !event.isCanceled && keyCode != KeyEvent.KEYCODE_MENU) {
                settings.key(if (keyCode == KeyEvent.KEYCODE_BUTTON_A) KeyEvent.KEYCODE_DPAD_CENTER else keyCode)
            }
            return true
        }
        if (palette.isOpen && (keyCode in SETTINGS_KEYS || keyCode == KeyEvent.KEYCODE_MENU)) {
            if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) {
                palette.key(
                    when (keyCode) {
                        KeyEvent.KEYCODE_BUTTON_A -> KeyEvent.KEYCODE_DPAD_CENTER
                        KeyEvent.KEYCODE_MENU -> KeyEvent.KEYCODE_BACK
                        else -> keyCode
                    },
                )
            }
            return true
        }
        if (keyCode != KeyEvent.KEYCODE_MENU && (!television || keyCode !in TV_SELECT_KEYS)) {
            return super.dispatchKeyEvent(event)
        }
        if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) openMenu()
        return true
    }

    /** `singleTask` delivers a later `am start` to the existing Activity. */
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        Native.applyOled(this, token, intent)
        Native.applyLighting(this, token)
        Native.applyUiSize(this, token)
        Native.applyEasyMode(this, token)
        Native.applyEcosystemMode(this, token)
        Native.applyTool(this, token)
        requestTankOrientation(intent.getStringExtra("tank_shape"))
        if (intent.getBooleanExtra(OPEN_SETTINGS, false)) {
            settings.open(intent.getBooleanExtra(DEFER_SCALE, false))
        }
    }

    private fun changeTankOrientation(tall: Boolean) {
        requestTankOrientation(if (tall) "tall" else "wide", onResolved = settings::orientationResolved)
    }

    private fun refreshTankOrientation() {
        requestTankOrientation(null, onResolved = settings::orientationResolved)
    }

    private fun requestTankOrientation(shape: String?, onResolved: ((Boolean) -> Unit)? = null): Int {
        val request = ++orientationRequest
        val tall = Native.tankIsTall(token, shape, IntConsumer {
            val tall = it != 0
            val orientation = tankOrientation(tall)
            runOnUiThread {
                if (isDestroyed) return@runOnUiThread
                onResolved?.invoke(tall)
                if (request != orientationRequest) return@runOnUiThread
                settings.setTankOrientation(tall)
                if (orientation != requestedOrientation) {
                    // Release the old surface and its last buffer before requesting rotation.
                    attachTankView()
                    requestedOrientation = orientation
                }
            }
        })
        return tankOrientation(tall)
    }

    private fun tankOrientation(tall: Boolean): Int =
        if (tall) {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        } else {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        }

    override fun onResume() {
        super.onResume()
        Native.applyPendingScale(this, token)
        Native.applyDebugOverlays(this, token)
        Native.started(token, app = true, tour = false, tourCard = false)
        Native.multiWindowMode(token, isInMultiWindowMode)
        settings.resume()
        palette.resume()
    }

    override fun onMultiWindowModeChanged(isInMultiWindowMode: Boolean, newConfig: Configuration) {
        super.onMultiWindowModeChanged(isInMultiWindowMode, newConfig)
        Native.multiWindowMode(token, isInMultiWindowMode)
    }

    override fun onPause() {
        // A stroke in progress ends here, without applying anything more.
        cancelTouch()
        palette.pause()
        settings.pause()
        Native.stopped(token)
        super.onPause()
    }

    override fun onDestroy() {
        Native.forgetGestureInsets(token)
        super.onDestroy()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) enterImmersiveMode() else cancelTouch()
    }

    /** Ends any gesture in progress (Rust drops the stroke and any ghost without applying it). */
    private fun cancelTouch() {
        touchHandler.removeCallbacks(holdTick)
        Native.touch(
            token, MotionEvent.ACTION_CANCEL, -1, 0f, 0f, SystemClock.uptimeMillis(),
            resources.displayMetrics.density,
        )
    }

    @Suppress("DEPRECATION") // systemUiVisibility on API 26–29
    private fun enterImmersiveMode() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            window.setDecorFitsSystemWindows(false)
            window.decorView.windowInsetsController?.let {
                it.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                it.hide(WindowInsets.Type.systemBars())
            }
        } else {
            window.decorView.systemUiVisibility = View.SYSTEM_UI_FLAG_LAYOUT_STABLE or
                View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or
                View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or View.SYSTEM_UI_FLAG_FULLSCREEN or
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
        }
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        Native.surfaceCreated(token, holder.surface)
        // A recreated surface needs the latest safe area even if Android has not redispatched it.
        sendSafeArea()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) =
        Native.surfaceChanged(token, width, height)

    override fun surfaceDestroyed(holder: SurfaceHolder) = Native.surfaceDestroyed(token)

    private val touchHandler by lazy { Handler(Looper.getMainLooper()) }

    /**
     * Ends the stroke's hold for a finger held still. It runs on the UI thread after the input
     * events already delivered, so a cancel Android sent inside the hold reaches Rust first.
     */
    private val holdTick = Runnable {
        Native.touch(
            token, Native.TOUCH_HOLD_TICK, -1, 0f, 0f, SystemClock.uptimeMillis(),
            resources.displayMetrics.density,
        )
    }

    /** Forwards the view's touches; others go unhandled, so none reach Rust twice. */
    private fun handleTouch(event: MotionEvent): Boolean {
        val density = resources.displayMetrics.density
        fun forward(action: Int, index: Int) {
            Native.touch(
                token, action, event.getPointerId(index), event.getX(index), event.getY(index),
                event.eventTime, density,
            )
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                forward(MotionEvent.ACTION_DOWN, event.actionIndex)
                if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                    touchHandler.removeCallbacks(holdTick)
                    touchHandler.postAtTime(holdTick, event.downTime + Native.TOUCH_HOLD_MS)
                    touchHandler.postAtTime(holdTick, event.downTime + Native.TOUCH_EDGE_HOLD_MS)
                }
            }
            MotionEvent.ACTION_MOVE ->
                for (index in 0 until event.pointerCount) forward(MotionEvent.ACTION_MOVE, index)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                forward(MotionEvent.ACTION_UP, event.actionIndex)
                if (event.actionMasked == MotionEvent.ACTION_UP) touchHandler.removeCallbacks(holdTick)
            }
            MotionEvent.ACTION_CANCEL -> {
                touchHandler.removeCallbacks(holdTick)
                Native.touch(token, MotionEvent.ACTION_CANCEL, -1, 0f, 0f, event.eventTime, density)
            }
            else -> return false
        }
        return true
    }

    companion object {
        internal const val OPEN_SETTINGS = "open_settings"
        internal const val DEFER_SCALE = "defer_scale"
        private val TV_SELECT_KEYS = setOf(KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_BUTTON_A)
        private val SETTINGS_KEYS = TV_SELECT_KEYS + setOf(
            KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN, KeyEvent.KEYCODE_DPAD_LEFT,
            KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_ESCAPE,
        )
    }
}
