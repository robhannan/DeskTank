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
 * relays whether an inspect card is pinned, for Back, and which tool is in hand, for the badge).
 */
internal class TankPalette(
    private val activity: Activity,
    private val token: Long,
    private val visibilityChanged: (Boolean) -> Unit,
    private val openSettings: () -> Unit,
    private val inspectChanged: (Boolean) -> Unit,
    private val toolChanged: (face: IntArray?) -> Unit,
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
            // A chosen tool is saved here, as Rust reports it, not on the main thread: a pause
            // that lands first would drop the session and lose the choice.
            if (event.startsWith("tool\t")) saveChosenTool(event)
            if (event.startsWith("brush\t")) saveBrushRadius(event)
            main.post {
                if (session !== current) return@post
                when (event) {
                    // The inspect card went up or away: Back dismisses it while it is up.
                    "pinned" -> inspectChanged(true)
                    "unpinned" -> inspectChanged(false)
                    else -> if (event.startsWith("tool\t")) {
                        tool(event)
                    } else if (!event.startsWith("brush\t") && isOpen) {
                        handle(event)
                    }
                }
            }
        })
    }

    /** `tool`, the spec, the face (empty for no tool) and whether it was just picked. */
    private fun saveChosenTool(event: String) {
        val parts = event.split('\t')
        if (parts.size >= 4 && parts[3] == "1") Native.saveTool(activity.applicationContext, parts[1])
    }

    /** `brush` and the radius in cells, after a pinch or the palette's size row changed it. */
    private fun saveBrushRadius(event: String) {
        event.substringAfter('\t').toIntOrNull()?.let { Native.saveBrushRadius(activity.applicationContext, it) }
    }

    private fun tool(event: String) {
        val parts = event.split('\t')
        if (parts.size < 4) return
        val face = parts[2].takeIf { it.length == FACE_PIXELS * 6 }?.let { hex ->
            IntArray(FACE_PIXELS) { 0xFF000000.toInt() or hex.substring(it * 6, it * 6 + 6).toInt(16) }
        }
        toolChanged(face)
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

    private companion object {
        const val FACE_PIXELS = 16 * 16
    }
}
