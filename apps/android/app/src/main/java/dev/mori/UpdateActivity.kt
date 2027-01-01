package dev.mori

import android.os.Bundle

/** Existing explicit activity intents use the same native workspace page. */
class UpdateActivity : MainActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        intent.putExtra("openUpdates", true)
        super.onCreate(savedInstanceState)
    }
}
