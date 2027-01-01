package dev.mori

import org.junit.Assert.*
import org.junit.Test
import dev.mori.MoriMaintenance as Policy

class NativeMaintenanceTest {
    @Test fun scopeAndSystemPermissionAreIndependent() {
        val active=Policy.CURRENT or Policy.VISIBLE
        val limited=active or Policy.BROWSE or Policy.SELECTED
        val view=Policy.library(limited,8)
        assertTrue(view and Policy.PARTIAL!=0)
        assertTrue(view and Policy.MANAGE_ROOT!=0)
        assertEquals(0,view and (Policy.MEDIA_ON or Policy.ADD_ROOT or Policy.FULL))
        assertEquals(3,Policy.result(Policy.ADJUST_PHOTOS,limited,3,3))
        assertEquals(2,Policy.result(Policy.ENABLE_PHOTOS,limited,3,3))
        assertEquals(1,Policy.result(Policy.ENABLE_PHOTOS,active or Policy.BROWSE,3,3))
        assertEquals(0,Policy.result(Policy.PICK_FOLDER,limited,3,4))
        assertEquals(0,Policy.result(Policy.PICK_FOLDER,limited xor Policy.VISIBLE,3,3))
        assertEquals(4,Policy.result(Policy.PICK_FOLDER,active,3,3))
        assertEquals(0,Policy.library(limited or Policy.BUSY,2) and Policy.MANAGE_ROOT)
        val full=Policy.library(active or Policy.BROWSE or Policy.IMAGES or Policy.VIDEO or Policy.SHARING,2)
        assertTrue(full and Policy.FULL!=0&&full and Policy.MEDIA_ON!=0)
    }
    @Test fun albumBatchesKeepStableIndicesAndRejectExpiredSummaries() {
        val data=LongArray(2+5*812)
        fun append(keys:List<Long>):Int{
            val prior=data[0].toInt()
            data[1]=keys.size.toLong()
            for((offset,k)in keys.withIndex()){
                val at=2+5*(prior+offset)
                data[at]=2
                data[at+1]=k
                data[at+2]=0
            }
            return Policy.albums(data,2+5*(prior+keys.size))
        }
        assertEquals(3,append(listOf(22L,33L,22L,44L)))
        assertEquals(2L,data[5])
        assertEquals(3L,data[16])
        assertEquals(300,append((1L..512L).toList()))
        assertEquals(300,append(listOf(22L,911L,33L)))
        assertEquals(4L,data[5])
        assertEquals(3L,data[10])
        assertEquals(-1,Policy.albums(longArrayOf(301,0),2))
        assertFalse(Policy.cached(false,1,1,0,1))
        assertFalse(Policy.cached(true,1,1,999,998))
        assertTrue(Policy.range(32,68,100))
        assertFalse(Policy.range(32,69,100))
        assertFalse(Policy.range(32,Long.MAX_VALUE,100))
    }
    @Test fun usageDoesNotCountTheOnlyRemainingPreviewAsRebuildable(){
        val sizes=StorageTotals()
        repeat(1100){sizes.add(0,100)}
        sizes.add(1,300)
        sizes.add(2,80)
        sizes.add(3,90)
        assertEquals(UsageSnapshot(110000,300,170,90),sizes.result())
        assertEquals(-1,Policy.usage(longArrayOf(0,0,0,0,2,-1),6))
    }
    @Test fun staleDiagnosticsAndInstallationReturnsCannotAdvance(){
        assertEquals(1,Policy.diagnostics(1 or 4,17,18))
        assertEquals(2,Policy.diagnostics(1 or 2,17,17))
        assertTrue(Policy.diagnostics(1 or 4,17,17) and 4!=0)
        assertEquals(0,Policy.diagnostics(4,17,17))
        val checked=1 or 2 or 8 or 16 or 32
        assertEquals(3,Policy.updateAction(checked,1,1))
        assertEquals(4,Policy.updateAction(checked or 64 or 128,1,1))
        for(flag in listOf(1,2,8,16,32,64)){
            assertEquals(0,Policy.updateAction((checked or 64 or 128) xor flag,1,1))
        }
        assertEquals(0,Policy.updateAction(checked or 64,1,2))
    }
}
