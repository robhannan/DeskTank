package io.github.robhannan.desktank

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color
import kotlin.math.roundToInt

internal fun Context.dp(value: Int): Int = (value * resources.displayMetrics.density).roundToInt()

/**
 * The menu button's icon: a slot in the HUD palette's pixel art (the colours are
 * `hud.rs`'s). It is built at a whole number of device pixels per art pixel, so
 * every art pixel is the same crisp square, and is about 44 dp across at the
 * normal UI size; [uiSize] steps that scale as the HUD's is, held to a quarter
 * of the screen's short side.
 */
internal fun Context.menuIcon(uiSize: Int = Native.UI_SIZE_NORMAL): Bitmap {
    val art = arrayOf(
        "FFFFFFFFFFF",
        "F.........F",
        "F.........F",
        "F.o.#####.F",
        "F.........F",
        "F.o.#####.F",
        "F.........F",
        "F.o.#####.F",
        "F.........F",
        "F.........F",
        "FFFFFFFFFFF",
    )
    val colours = mapOf(
        'F' to Color.rgb(0x2a, 0x36, 0x48), // frame
        '.' to Color.rgb(0x16, 0x22, 0x34), // icon background
        '#' to Color.rgb(0xd8, 0xe4, 0xf0), // icon ink
        'o' to Color.rgb(0x6f, 0xb3, 0xe0), // open tab
    )
    val usual = (dp(44).toDouble() / art.size).roundToInt().coerceAtLeast(2)
    val screen = resources.displayMetrics
    val fits = (minOf(screen.widthPixels, screen.heightPixels) / 4 / art.size).coerceAtLeast(1)
    val scale = Native.uiScale(uiSize, usual).coerceIn(1, maxOf(usual, fits))
    val side = art.size * scale
    val pixels = IntArray(side * side) { i ->
        colours.getValue(art[i / side / scale][i % side / scale])
    }
    return Bitmap.createBitmap(pixels, side, side, Bitmap.Config.ARGB_8888)
}
