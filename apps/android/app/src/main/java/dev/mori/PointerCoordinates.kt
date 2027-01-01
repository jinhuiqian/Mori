package dev.mori

/** Preserve interior mapping, but normalized 1 must stay inside the last screen pixel. */
internal fun screenPixel(value:Double,extent:Int):Float {
 val pixel = MoriMirror.screenPixel(value, extent)
 require(pixel.isFinite())
 return pixel
}
