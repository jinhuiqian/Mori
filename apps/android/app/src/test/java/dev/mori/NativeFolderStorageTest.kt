package dev.mori

import java.io.File
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NativeFolderStorageTest {
    @get:Rule val temp=TemporaryFolder()

    @Test fun persistedReadIsReleasedOnlyForLastOwner(){
        val own=setOf("dir")
        fun remove(another:Boolean)=MoriFolders.change(MoriFolders.REMOVE,own,own,other=another,selected="dir")
        assertTrue(remove(false).release)
        assertFalse(remove(true).release)
        assertTrue(remove(true).assigned.isEmpty())
        val old=MoriFolders.change(MoriFolders.ADD,emptySet(),own,selected="dir")
        assertFalse(old.take||old.forgetStale)
        val fresh=MoriFolders.change(MoriFolders.ADD,emptySet(),emptySet(),selected="dir")
        assertTrue(fresh.take&&fresh.forgetStale)
        assertEquals(own,fresh.assigned)
    }

    @Test fun oldRootsHaveOneOwnerAndNeverDisplaceExistingSelections(){
        val saved=(1..7).map{"dir$it"}.toSet()
        val legacy=setOf("a","b")
        fun migrate(unique:Boolean)=MoriFolders.change(MoriFolders.MIGRATE,saved,emptySet(),
            unassigned=setOf("other"),legacy=legacy,unique=unique)
        assertEquals(saved,migrate(false).assigned)
        assertEquals(setOf("other","a","b"),migrate(false).unassigned)
        val known=migrate(true)
        assertEquals(saved+"a",known.assigned)
        assertEquals(setOf("a"),known.aliases)
        assertEquals(setOf("other","b"),known.unassigned)
        assertEquals(listOf("a"),MoriFolders.visible(known.assigned,legacy))
        assertThrows(BridgeFailure::class.java){
            MoriFolders.change(MoriFolders.ADD,known.assigned,known.assigned,selected="new")
        }
        assertFalse(MoriFolders.change(MoriFolders.ADD,known.assigned,known.assigned,selected="a").take)
    }

    @Test fun previewCleanupPreservesMissingOrTruncatedOriginals(){
        val base=temp.root
        val previews=temp.newFolder("sent-previews")
        val rows=(1..3).map{index->
            val id=index.toString().padStart(36,'0')
            File(previews,"$id.jpg").writeBytes(ByteArray(11))
            val name="示例$index.png"
            if(index!=3){
                val dir=File(base,"sent-originals/$id").apply{mkdirs()}
                File(dir,name).writeBytes(ByteArray(if(index==1)20 else 3))
            }
            SentFile(id,name,20,preview="$id.jpg",original=name)
        }
        fun measure():UsageSnapshot{
            val usage=StorageTotals()
            MoriOriginals.measure(base,rows,usage){true}
            return usage.result()
        }
        assertEquals(UsageSnapshot(23,0,33,11),measure())
        val after=rows.map{MoriOriginals.clearPreview(base,it)}
        assertEquals("",after[0].preview)
        assertEquals(rows.drop(1),after.drop(1))
        assertEquals(UsageSnapshot(23,0,22,0),measure())
        assertEquals(20L,MoriOriginals.lookup(base,rows[0].id,rows[0].original)?.length())
        assertTrue(File(previews,rows[2].preview).isFile)
        assertThrows(IllegalStateException::class.java){MoriOriginals.measure(base,rows,StorageTotals()){false}}
    }
}
