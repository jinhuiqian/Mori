package dev.mori

import android.os.Bundle

/** Existing explicit activity intents use the same native workspace page. */
class PhoneLibraryActivity : MainActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        intent.putExtra("openLibrary", true)
        if(intent.hasExtra("libraryPeer")&&
            (intent.getStringExtra("libraryPeer")!=ComputerAccess.peer(this)||
             intent.getLongExtra("libraryGeneration",-1L)!=Bridge.presentationGeneration.get())){
            intent.removeExtra("openLibrary")
            android.widget.Toast.makeText(this,"设备已切换，请在当前电脑重新发起。",android.widget.Toast.LENGTH_SHORT).show()
        }
        super.onCreate(savedInstanceState)
    }
}
