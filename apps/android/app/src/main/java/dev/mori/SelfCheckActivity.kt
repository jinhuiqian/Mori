package dev.mori

import android.os.Bundle

/** Existing explicit activity intents use the same native workspace page. */
class SelfCheckActivity : MainActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        intent.putExtra("openDiagnostics", true)
        super.onCreate(savedInstanceState)
    }
}
