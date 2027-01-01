package dev.mori

import java.io.File
import java.io.IOException

/** Rust manages only the sealed envelope. Key material and JSON stay on Android. */
internal class MoriReplicaFile(base:File,private val peer:String,private val history:Boolean){
    companion object { init { System.loadLibrary("mori_android") } }
    private val root=base.absolutePath
    private val version=LongArray(5){-1L}
    val bytes get()=version[0].coerceAtLeast(0)

    private external fun access(root:String,peer:String,history:Boolean,version:LongArray,payload:ByteArray?):ByteArray?

    @Synchronized fun read():ByteArray? {
        val data=access(root,peer,history,version,null)?:throw IOException("Cannot open replica")
        return data.takeUnless{it.isEmpty()}
    }
    @Synchronized fun write(data:ByteArray){
        if(access(root,peer,history,version,data)==null)throw IOException("Cannot commit replica")
    }
}
