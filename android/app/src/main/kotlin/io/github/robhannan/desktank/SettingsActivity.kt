package io.github.robhannan.desktank

import android.app.Activity
import android.content.Intent
import android.os.Bundle

/** The system Dream picker opens Settings in the launcher tank. */
class SettingsActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        startActivity(Intent(this, DeskTankActivity::class.java)
            .putExtra(DeskTankActivity.OPEN_SETTINGS, true)
            .putExtra(DeskTankActivity.DEFER_SCALE, true))
        finish()
    }
}
