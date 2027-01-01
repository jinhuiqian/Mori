package dev.mori

internal object MoriMedia {
    init { System.loadLibrary("mori_android") }

    private external fun plan(width:Int,height:Int,edge:Int,attempt:Int,compatible:Boolean):Long

    @JvmInline
    value class Preview(private val packed:Long) {
        val width get()=(packed ushr 24).toInt() and 0xFFFFFF
        val height get()=packed.toInt() and 0xFFFFFF
        val quality get()=(packed ushr 48).toInt()
    }

    fun preview(width:Int,height:Int,edge:Int,attempt:Int,compatible:Boolean):Preview {
        val result=plan(width,height,edge,attempt,compatible)
        check(result!=0L){"preview_large"}
        return Preview(result)
    }
}
