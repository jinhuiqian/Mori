package dev.mori

import org.junit.Assert.*
import org.junit.Test

class NativeHomeTest {
    @Test fun jniRoutesFramesAndPrivacy() {
        val home = MoriWorkspace.homeRoute(0, 0, 0)
        val clips = MoriWorkspace.homeRoute(home, 1, 1)
        val settings = MoriWorkspace.homeRoute(clips, 1, 7)
        assertEquals(clips, MoriWorkspace.homeRoute(settings, 3, 0))
        assertEquals(0, home and 15)
        val phone = MoriWorkspace.homeFrame(clips, 15, 400.0, 820.0, 14.0)
        assertEquals(0x810, (phone ushr 16).toInt() and 4095)
        assertEquals(1, (phone ushr 10).toInt() and 3)
        assertEquals(62L, (phone ushr 44) and 255L)
        assertEquals(2L, (MoriWorkspace.homeFrame(clips, 15, 700.0, 380.0, 14.0) ushr 10) and 3L)
        assertEquals(-1L, MoriWorkspace.homeFrame(clips, 15, Double.NaN, 600.0, 14.0))
        val spec=MoriWorkspace.homeMotion(0,1,false)
        assertEquals(170, spec and 65535)
        assertEquals(5, (spec shr 16).toByte().toInt())
        assertEquals(76, spec ushr 24)
        assertEquals(0, MoriWorkspace.homeMotion(1, 8, true) and 65535)
        assertTrue(MoriWorkspace.homeEase(false, .5) in 0.0..1.0)
        assertTrue(MoriWorkspace.homeCurrent(15, 3, 3))
        assertFalse(MoriWorkspace.homeCurrent(15, 3, 4))
        for (flag in listOf(1, 2, 4, 8)) assertFalse(MoriWorkspace.homeCurrent(15 xor flag, 3, 3))
    }
}
