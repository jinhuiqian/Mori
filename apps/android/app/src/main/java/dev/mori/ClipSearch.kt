package dev.mori

/** The store applies the query only to unprotected rows. The original text is
 * looked up by ID and version for copy, expand, conversion and deletion. */
internal class ClipSearch(input: String) {
    val active = input.isNotEmpty()
    private val tokens = if(input.isEmpty()) emptyList() else input.trim().split(spaces).filter { it.isNotEmpty() }.distinctBy { it.lowercase(java.util.Locale.ROOT) }
    fun matches(text: String) = tokens.all { text.contains(it,ignoreCase=true) }

    fun preview(text: String, limit: Int): String {
        if(limit<=0)return ""
        fun edge(at:Int):Int {
            val i=at.coerceIn(0,text.length)
            return if(i>0 && i<text.length && text[i].isLowSurrogate()) i-1 else i
        }
        var first=Int.MAX_VALUE
        var firstEnd=0
        var last=-1
        var lastEnd=0
        for(token in tokens.take(8)){
            val hit=text.indexOf(token,ignoreCase=true)
            if(hit<0)continue
            if(hit<first){first=hit;firstEnd=hit+token.length}
            else if(hit==first)firstEnd=maxOf(firstEnd,hit+token.length)
            if(hit>=last){last=hit;lastEnd=maxOf(lastEnd,hit+token.length)}
        }
        if(last<0)return text.take(edge(limit))
        val budget=minOf(limit,236)
        if(last-firstEnd>34 && budget>=48){
            val begin=edge(first-5)
            // Preserve the entire first term (including long identifiers),
            // reserving enough space for the other hit and its separator.
            val available=(budget-(lastEnd-last)-13).coerceAtLeast(8)
            val end=edge(minOf(firstEnd+7,begin+available))
            val tail=edge(last-6)
            val stop=edge(tail+budget-(end-begin)-5)
            val a=text.substring(begin,end).replace(spaces," ").trim()
            val b=text.substring(tail,stop).replace(spaces," ").trim()
            return (if(begin>0)"…" else "")+a+" … "+b+if(stop<text.length)"…" else ""
        }
        if(first<=12 && text.take(last).none{it=='\r'||it=='\n'})return text.take(edge(limit))
        val start=edge(first-8)
        val end=edge(start+budget)
        val body=text.substring(start,end).replace(spaces," ").trim()
        return (if(start>0) "…" else "") + body + if(end<text.length) "…" else ""
    }

    // Ranges address the displayed string only. Selection/copy still uses
    // the original immutable history row and its version.
    fun highlights(text:String):List<IntRange>{
        if(tokens.isEmpty()||text.isEmpty()||text.length>4096)return emptyList()
        val boundaries=java.text.BreakIterator.getCharacterInstance(java.util.Locale.ROOT)
        boundaries.setText(text)
        val found=ArrayList<IntRange>()
        for(term in tokens.take(8)){
            var pos=0
            for(n in 0 until 4){
                val at=text.indexOf(term,pos,ignoreCase=true)
                if(at<0)break
                pos=at+term.length
                val start=if(boundaries.isBoundary(at))at else boundaries.preceding(at)
                val end=if(boundaries.isBoundary(pos))pos else boundaries.following(pos)
                if(start>=0 && end>start)found.add(start until end)
            }
        }
        found.sortBy{it.first}
        val result=ArrayList<IntRange>()
        for(span in found){
            val old=result.lastOrNull()
            if(old!=null && span.first<=old.last+1)result[result.lastIndex]=old.first..maxOf(old.last,span.last)
            else result.add(span)
        }
        return result
    }

    companion object {
        private val spaces = Regex("[\\s\\p{Z}]+")
        val empty = ClipSearch("")
    }
}

internal fun MutableList<ClipItem>.selectRemaining(items: List<ClipItem>) {
    val seen = toHashSet()
    addAll(items.filter { !it.secret && seen.add(it) })
}
