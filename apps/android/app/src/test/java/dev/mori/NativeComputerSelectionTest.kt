package dev.mori

import android.content.SharedPreferences
import java.lang.reflect.Proxy
import org.json.JSONArray
import org.junit.Assert.*
import org.junit.Test

class NativeComputerSelectionTest {
    private fun pc(i:Int)=RememberedComputer("id$i","电脑 $i","uri-$i")

    @Test fun preIndexPairIsRetainedAndNinthIsRejectedBeforeWriting(){
        val old=(1..6).map(::pc)
        val prepared=MoriComputers.prepare(old,pc(7),pc(8),MoriComputers.PAIR)
        assertEquals((1..8).map(::pc),prepared.rows)
        val full=prepared.rows
        val failure=assertThrows(BridgeFailure::class.java){
            MoriComputers.prepare(full,pc(8),pc(9),MoriComputers.PAIR)
        }
        assertEquals("DEVICE_LIMIT",failure.code)
        assertEquals(full,MoriComputers.prepare(full,pc(8),pc(1),MoriComputers.LOCAL).rows)
        val same=MoriComputers.prepare(emptyList(),pc(1),pc(1),MoriComputers.PAIR)
        assertEquals(listOf(pc(1)),same.rows)
    }

    @Test fun aDelayedOrDifferentTapCannotTakeOverTheDesktopAfterReconnection(){
        val tap=MoriComputers.Takeover("pc",17,5_000L)
        assertTrue(tap.current("pc",17,6_000L))
        assertFalse(tap.current("pc",17,35_000L))
        assertFalse(tap.current("pc",18,6_000L))
        assertFalse(tap.current("other",17,6_000L))
        assertFalse(tap.current("pc",17,0L))
    }

    @Test fun selectionUsesLatestAddressAndIgnoresOldConfirmations(){
        val refreshed=pc(2).copy(uri="updated")
        val devices=listOf(pc(1),refreshed)
        val change=MoriComputers.prepare(devices,pc(1),pc(2),MoriComputers.LOCAL)
        assertTrue(change.pending&&change.switch)
        assertEquals(refreshed,change.selected)
        val same=MoriComputers.prepare(devices,refreshed,pc(2),MoriComputers.REMOTE)
        assertFalse(same.switch||same.pending)
        assertThrows(BridgeFailure::class.java){MoriComputers.prepare(devices,pc(1),pc(3),MoriComputers.REMOTE)}
        assertTrue(MoriComputers.stillCurrent(3,3,9,9,true,true))
        assertFalse(MoriComputers.stillCurrent(3,4,9,9,true,true))
        assertFalse(MoriComputers.stillCurrent(3,3,9,10,true,true))
        assertFalse(MoriComputers.stillCurrent(3,3,9,9,true,false))
    }

    @Test fun oneCommitPerChangeAndDiscoveryDoesNotClearAPendingSelection(){
        val saved=mutableMapOf<String,String>()
        val staged=mutableMapOf<String,String?>()
        var commits=0
        val editor=Proxy.newProxyInstance(javaClass.classLoader,arrayOf(SharedPreferences.Editor::class.java)){proxy,method,args->
            when(method.name){
                "putString"->{staged[args[0] as String]=args[1] as String;proxy}
                "remove"->{staged[args[0] as String]=null;proxy}
                "commit"->{
                    staged.forEach{(k,v)->if(v==null)saved.remove(k) else saved[k]=v}
                    commits++;staged.clear();true
                }
                else->error(method.name)
            }
        } as SharedPreferences.Editor
        val old=listOf(pc(1))
        val add=MoriComputers.prepare(old,pc(1),pc(2),MoriComputers.PAIR)
        MoriComputers.stage(editor,add,old){"sealed-$it"}
        assertTrue(saved.isEmpty())
        editor.commit()
        assertEquals("sealed-uri-2",saved["pair"])
        assertEquals(2,JSONArray(saved.getValue("devices").removePrefix("sealed-")).length())
        val local=MoriComputers.prepare(add.rows,pc(2),pc(1),MoriComputers.LOCAL)
        MoriComputers.stage(editor,local,add.rows){"sealed-$it"}.commit()
        assertEquals(pc(1).id,saved["selectPending"])
        val move=MoriComputers.prepare(add.rows,null,pc(1).copy(uri="alternate"),MoriComputers.PAIR)
        MoriComputers.stage(editor,move,add.rows,true){"sealed-$it"}.commit()
        assertEquals("sealed-alternate",saved["pair"])
        assertEquals(pc(1).id,saved["selectPending"])
        val remote=MoriComputers.prepare(move.rows,pc(1),pc(2),MoriComputers.REMOTE)
        MoriComputers.stage(editor,remote,move.rows){"sealed-$it"}.commit()
        assertFalse("selectPending" in saved)
        assertEquals(4,commits)
    }
}
