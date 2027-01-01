package dev.mori

/** The Rust workspace consumes labels, sizes and selection metadata only. */
internal object MoriLists {
    init { System.loadLibrary("mori_android") }
    private external fun files(data: LongArray, used: Int): Int
    private external fun history(data: LongArray, used: Int): Int
    external fun edit(length: Int, minute: Int, repeat: Int, labels: Int, attachments: Int): Int

    val formats = listOf("全部","文本","颜色","路径","链接","代码")
    val kinds = listOf("全部","图片","视频","文档","其他")
    val orders = listOf("最新","最早","名称","大小")
    private val whitespace = Regex("\\s+")

    fun <T> visible(rows: List<T>, input: String, kind: Int, order: Int,
                    name: (T)->String, size: (T)->Long): List<T> {
        val query=input.trim().lowercase().replace(whitespace," ")
        if(rows.isEmpty() || query.isEmpty() && kind==0 && order==0) return rows
        require(rows.size<=50_000)
        val labels=if(query.isNotEmpty() || kind!=0 || order==2) rows.map { name(it).lowercase() } else emptyList()
        val offset=5+2*rows.size
        val units=labels.sumOf { it.length.toLong() }+query.length
        require(units<=4L*((1 shl 20)-offset))
        val data=LongArray(offset+(units.toInt()+3)/4)
        data[0]=rows.size.toLong()
        data[1]=kind.toLong()
        data[2]=order.toLong()
        data[3]=query.length.toLong()
        data[4]=units
        var position=0
        fun append(value:String){
            for(c in value){
                val word=offset+position/4
                data[word]=data[word] or (c.code.toLong() shl (16*(position%4)))
                position++
            }
        }
        append(query)
        rows.forEachIndexed { i,row->
            val label=labels.getOrNull(i).orEmpty()
            data[5+2*i]=label.length.toLong()
            data[6+2*i]=size(row)
            append(label)
        }
        val count=files(data,data.size)
        check(count in 0..rows.size)
        return List(count){rows[data[it].toInt()]}
    }

    fun historyIndices(rows:List<ClipboardHistoryRow>,query:String,kind:Int,limit:Int)=
        historyIndices(rows,ClipSearch(query),kind,limit)
    fun historyIndices(rows:List<ClipboardHistoryRow>,query:ClipSearch,kind:Int,limit:Int):Pair<Int,IntArray>{
        require(rows.size<=1000)
        val words=LongArray(rows.size+3)
        words[0]=kind.toLong()
        words[1]=if(query.active)1 else 0
        words[2]=limit.toLong()
        rows.forEachIndexed { i,row->
            words[3+i]=if(row.secret) -1L else {
                val type=if(kind==0)0 else row.shape() and 255
                type*2L + if(query.active && (kind==0||kind==type+1) && query.matches(row.text)) 1L else 0L
            }
        }
        val count=history(words,words.size)
        check(count in 0..rows.size)
        return words[0].toInt() to IntArray(count){words[it+1].toInt()}
    }
}
