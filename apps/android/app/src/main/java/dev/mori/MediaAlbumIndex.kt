package dev.mori

internal data class MediaAlbum(val id: String, val name: String, val count: Int)

internal class MediaAlbumIndex {
    // Three words encode up to 21 ASCII characters of a bucket ID. IDs are
    // never hashed, so two folders cannot share a count due to a collision.
    private val data=LongArray(2+5*(300+512))
    private val labels=ArrayList<Pair<String,String>>()
    private val ids=arrayOfNulls<String>(512)
    private var pending=0

    private fun queue(id:String) {
        require(id.length in 1..21)
        val at=2+5*(labels.size+pending)
        data[at]=id.length.toLong()
        data[at+1]=0;data[at+2]=0
        id.forEachIndexed{i,c->
            require(c.code in 1..127)
            val word=at+(i+1)/8
            data[word]=data[word] or (c.code.toLong() shl (((i+1)%8)*8))
        }
        ids[pending++]=id
    }

    private inline fun flush(name:(Int)->String?){
        if(pending==0)return
        data[0]=labels.size.toLong()
        data[1]=pending.toLong()
        val count=MoriMaintenance.albums(data,2+5*(labels.size+pending))
        check(count in labels.size..300)
        for(i in labels.size until count){
            val index=data[2+5*i+4].toInt()
            labels.add(checkNotNull(ids[index]) to (name(index)?:"未命名相册").take(100))
        }
        ids.fill(null,0,pending)
        pending=0
    }

    fun add(id:String,name:()->String?){
        queue(id)
        flush{name()}
    }

    fun scan(cursor:android.database.Cursor,guard:()->Unit){
        val positions=IntArray(512)
        fun commit(){
            val last=cursor.position
            flush{index->
                check(cursor.moveToPosition(positions[index])){"changed"}
                cursor.getString(1)
            }
            if(last!=cursor.position&&last<cursor.count)check(cursor.moveToPosition(last)){"changed"}
        }
        var scanned=0
        while(cursor.moveToNext()){
            if((scanned++ and 127)==0)guard()
            val id=cursor.getString(0)?:continue
            if(id.length !in 1..21||id.any{it.code !in 1..127})continue
            positions[pending]=cursor.position
            queue(id)
            if(pending==ids.size)commit()
        }
        commit()
    }
    fun snapshot():List<MediaAlbum> = labels.mapIndexed{i,(id,name)->
        MediaAlbum(id,name,data[2+5*i+3].toInt())
    }
}

internal class MediaAlbumCache {
    private data class Entry(val revision: Long, val created: Long, val albums: List<MediaAlbum>)
    private val entries = arrayOfNulls<Entry>(2)

    @Synchronized fun read(video: Boolean, revision: Long, now: Long, full:Boolean=true): List<MediaAlbum>? =
        entries[if (video) 1 else 0]?.takeIf { MoriMaintenance.cached(full,it.revision,revision,it.created,now) }?.albums

    @Synchronized fun remember(video: Boolean, revision: Long, now: Long, albums: List<MediaAlbum>) {
        entries[if (video) 1 else 0] = Entry(revision, now, albums)
    }

    @Synchronized fun clear() {
        entries.fill(null)
    }
}
