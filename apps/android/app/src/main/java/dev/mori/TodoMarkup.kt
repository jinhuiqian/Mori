package dev.mori

/** Rust owns parsing. Label offsets and source URLs stay local to this projection. */
internal object TodoMarkup {
    const val BOLD=1
    const val ITALIC=2
    const val CODE=4
    const val LINK=8
    const val HEADING=16
    const val QUOTE=32
    data class Run(val start:Int,val end:Int,val style:Int,val url:String?)
    data class Body(val text:String,val runs:List<Run> = emptyList())

    private fun web(raw:String):String? = raw.takeIf {
        it.length<=2048 && runCatching {
            val uri=java.net.URI(it)
            uri.scheme in listOf("http","https") && uri.rawUserInfo==null && uri.host!=null
        }.getOrDefault(false)
    }
    fun render(raw:String):Body {
        if(raw.none{it in "*_\u0060[#>-\r"})return Body(raw)
        val data=MoriEditor.markup(raw)?:return Body(raw)
        val size=data.firstOrNull()?:return Body(raw)
        if(size !in 0..raw.length || size>=data.size || (data.size-size-1)%5!=0)return Body(raw)
        val out=CharArray(size){data[it+1].toChar()}.concatToString()
        if(data.size==size+1)return Body(out)
        val runs=ArrayList<Run>()
        for(i in size+1 until data.size step 5){
            val start=data[i]
            val end=data[i+1]
            val style=data[i+2]
            if(start !in 0 until end||end>size)return Body(raw)
            val a=data[i+3]
            val b=data[i+4]
            val url=if(style and LINK!=0 && a in 0 until b && b<=raw.length)web(raw.substring(a,b))else null
            runs.add(Run(start,end,style,url))
        }
        return Body(out,runs)
    }
    fun plain(text:String)=render(text).text
    fun hasLink(text:String,url:String)=render(text).runs.any{it.url==url}
}
