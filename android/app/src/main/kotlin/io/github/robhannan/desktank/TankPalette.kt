package io.github.robhannan.desktank

import android.app.Activity
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import java.util.function.Consumer

/**
 * The tank tools: the HUD palette Rust draws over the tank (SPEC §3.6). Touches and
 * D-pad keys go to Rust while it is open, and Rust says when it closes or when its
 * Settings slot is used. This holds no tank state, only whether the palette is up (and
 * relays whether an inspect card is pinned, for Back).
 */
internal class TankPalette(
    private val activity: Activity,
    private val token: Long,
    private val visibilityChanged: (Boolean) -> Unit,
    private val openSettings: () -> Unit,
    private val inspectChanged: (Boolean) -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private var session: Any? = null
    private var selectionLabel: Toast? = null
    var isOpen = false
        private set

    fun resume() {
        val current = Any()
        session = current
        Native.setPaletteListener(token, Consumer { event ->
            main.post {
                if (session !== current) return@post
                when (event) {
                    // The inspect card went up or away: Back dismisses it while it is up.
                    "pinned" -> inspectChanged(true)
                    "unpinned" -> inspectChanged(false)
                    else -> if (isOpen) handle(event)
                }
            }
        })
    }

    fun pause() {
        session = null
        inspectChanged(false)
        selectionLabel?.cancel()
        selectionLabel = null
        // The host's stopped callback closes the palette and clears its listener in Rust.
        if (isOpen) close()
    }

    fun open() {
        if (isOpen || session == null) return
        selectionLabel?.cancel()
        selectionLabel = null
        isOpen = true
        visibilityChanged(true)
        Native.openPalette(token, activity.resources.displayMetrics.density)
    }

    /** Forwards a key; if Rust has no palette to take it, it is closed here too. */
    fun key(keyCode: Int) {
        if (!Native.paletteKey(token, keyCode) && isOpen) close()
    }

    private fun handle(event: String) {
        close()
        if (event == "settings") {
            openSettings()
        } else if (event.startsWith("selected\t")) {
            selectionLabel = Toast.makeText(activity, event.substringAfter('\t'), Toast.LENGTH_SHORT)
            selectionLabel?.show()
        }
    }

    private fun close() {
        isOpen = false
        visibilityChanged(false)
    }
}
