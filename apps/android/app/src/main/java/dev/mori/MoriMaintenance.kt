package dev.mori

/** JNI only sees permission facts, revision numbers, counts and file sizes. */
internal object MoriMaintenance {
    init { System.loadLibrary("mori_android") }

    const val CURRENT=1
    const val VISIBLE=2
    const val BROWSE=4
    const val IMAGES=8
    const val VIDEO=16
    const val SELECTED=32
    const val SHARING=64
    const val BUSY=128

    const val TOGGLE_BROWSE=1
    const val TOGGLE_MEDIA=2
    const val MEDIA_ON=4
    const val ADD_ROOT=8
    const val MANAGE_ROOT=16
    const val PARTIAL=32
    const val FULL=64
    const val ASK=128

    const val ENABLE_PHOTOS=1
    const val ADJUST_PHOTOS=2
    const val PICK_FOLDER=3
    const val INSTALL=4
    const val BACKGROUND=5

    external fun library(bits:Int,folders:Int):Int
    external fun result(request:Int,bits:Int,expected:Long,current:Long):Int
    external fun albums(data:LongArray,used:Int):Int
    external fun cached(full:Boolean,revision:Long,current:Long,created:Long,now:Long):Boolean
    external fun range(offset:Long,count:Long,size:Long):Boolean
    external fun usage(data:LongArray,used:Int):Int
    external fun diagnostics(flags:Int,expected:Long,current:Long):Int
    external fun updateAction(bits:Int,epoch:Long,selected:Long):Int
}
