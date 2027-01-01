package dev.mori
import android.os.Bundle
import android.content.Intent
import androidx.activity.ComponentActivity
class ReceivedFilesActivity:ComponentActivity(){override fun onCreate(savedInstanceState:Bundle?){super.onCreate(savedInstanceState);startActivity(Intent(this,MainActivity::class.java));finish()}}
