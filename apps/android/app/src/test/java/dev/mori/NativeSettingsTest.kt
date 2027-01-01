package dev.mori

import org.junit.Assert.*
import org.junit.Test

class NativeSettingsTest {
    private val ready=SetupFacts(true,false,true,true,true)
    private fun plan(f:SetupFacts=ready,wanted:Boolean=true,active:Boolean=false,waiting:Boolean=false,
                     listener:Boolean=false)=MoriPermissions.settingsPlan(f,wanted,active,waiting,listener)

    @Test fun optionalVerificationPermissionsNeverBlockConnection(){
        assertEquals(8,plan() and 8)
        assertEquals(0,plan() and 64)
        assertEquals(128,plan() and 128)
        assertEquals(64,plan(ready.copy(sms=true)) and (128 or 64))
        assertEquals(64 or 128,plan(listener=true) and (128 or 64))
        assertEquals(8,plan(listener=true) and 8)
    }

    @Test fun onlyTheRelevantConnectionActionIsVisible(){
        assertEquals(4,plan(ready.copy(paired=false,background=false),false) and 60)
        val missing=ready.copy(notifications=false,battery=false,background=false)
        assertEquals(2 or 32,plan(missing) and 63)
        assertEquals(2 or 16,plan(missing,active=true,waiting=true) and 63)
        assertEquals(2,plan(missing,waiting=true) and 63)
        assertEquals(1 or 32,plan(missing.copy(battery=true)) and 63)
        assertEquals(32,plan(wanted=false) and 63)
    }

    @Test fun librarySummaryDescribesOnlyTheCurrentComputersEffectiveGrant(){
        val all=MoriMaintenance.IMAGES or MoriMaintenance.VIDEO
        assertEquals(LibraryScope("未开启",false),libraryScope(false,true,all,2))
        assertEquals(LibraryScope("未共享内容",false),libraryScope(true,false,all,0))
        assertEquals("2 个文件夹",libraryScope(true,false,all,2).label)
        assertEquals("全部照片",libraryScope(true,true,MoriMaintenance.IMAGES,0).label)
        assertEquals("全部视频",libraryScope(true,true,MoriMaintenance.VIDEO,0).label)
        assertEquals("全部照片与视频",libraryScope(true,true,all,0).label)
        assertEquals("部分照片或视频 · 2 个文件夹",libraryScope(true,true,MoriMaintenance.SELECTED,2).label)
    }
    @Test fun sharedFolderAliasesGiveTheShortestLocalClueOnlyForDuplicates(){
        val rows=listOf(FolderRow("a","资料"),FolderRow("b","资料"),FolderRow("c","发票"))
        val result=distinguishFolders(rows){uri->
            check(uri!="c")
            listOf("手机存储",if(uri=="a")"合同" else "会议","收件","资料")
        }
        assertEquals(listOf("合同 / 收件","会议 / 收件",""),result.map{it.place})
        assertEquals(rows.map{it.label},result.map{it.label})
        val ambiguous=distinguishFolders(rows){emptyList()}
        assertNotEquals(ambiguous[0].place,ambiguous[1].place)
        assertFalse(changedFolderName(" 资料 ","资料"))
        assertFalse(changedFolderName("换\n行","资料"))
        assertTrue(changedFolderName("实际使用的资料","资料"))
    }
    @Test fun statusAndProgressFitAtNarrowAndWideTextSizes(){
        for(width in listOf(220,400)){
            val row=IntArray(24)
            intArrayOf(width,1000,160,28,105,26,44,1).copyInto(row)
            assertTrue(MoriSetup.layout(row))
            assertEquals(width==220,row[5]>=row[1]+row[3])
            assertTrue(row[4]+row[6]<=width)
            assertTrue(row[9]>=maxOf(row[5]+row[7],row[1]+row[3]))
            assertEquals(4,row[15])
            assertEquals(row[13]+row[15]+14,row[16])
        }
    }
}
