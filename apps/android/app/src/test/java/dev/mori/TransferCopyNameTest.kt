package dev.mori

import org.junit.Assert.*
import org.junit.Test

class TransferCopyNameTest {
    @Test fun ordinaryNamesAreUnchanged() {
        for (name in listOf("报价单 V2.xlsx","日程 🌤️.ics","预算 (2).pdf","报告.tar.gz",".env")) {
            assertEquals(name,transferCopyName(name))
        }
    }

    @Test fun handlesReservedNamesAndControlCharactersWithoutChangingTheExtension() {
        assertEquals("_CON.notes.pdf",transferCopyName("CON.notes.pdf"))
        assertEquals("_lPt².zip",transferCopyName("lPt².zip"))
        assertEquals("_CONOUT$.txt",transferCopyName("CONOUT$.txt"))
        assertEquals("会议_讨论_.pdf",transferCopyName("会议:讨论?.pdf. "))
        assertEquals("报告_txt.pdf",transferCopyName("报告\u202etxt.pdf"))
        assertEquals("附件.bin",transferCopyName(".. "))
        assertEquals("_.mori-handoff.json",transferCopyName(".mori-handoff.json"))
        assertFalse(transferCopyName("..\\内部/测试.txt").contains(Regex("""[/\\]""")))
    }

    @Test fun keepsRevisionAndExtensionWithinBothPlatformsLimits() {
        for (stem in listOf("文".repeat(155),"A".repeat(204),"📑".repeat(80),"e\u0301".repeat(92))) {
            for (end in listOf("_v12.docx","_v12.tar.gz","_v12.pdf")) {
                val fixed=transferCopyName(stem+end)
                assertTrue(fixed.length <= 180 && fixed.toByteArray().size <= 255)
                assertTrue(fixed.endsWith(end))
                assertTrue(fixed.contains("…"))
                assertFalse(fixed.contains("…\u0301"))
                assertEquals(fixed,fixed.toByteArray().toString(Charsets.UTF_8))
                assertEquals(fixed,transferCopyName(fixed))
            }
        }
    }
}
