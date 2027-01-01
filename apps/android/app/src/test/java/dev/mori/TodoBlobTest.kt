package dev.mori

import org.junit.Assert.*
import org.junit.Test
import java.io.*
import java.security.MessageDigest

class TodoBlobTest {
 @Test fun copyIsBoundedAndTruncationFails(){val bytes=ByteArray(70000){(it*13).toByte()};val input=ByteArrayInputStream(bytes);val output=ByteArrayOutputStream();TodoBlobs.copy(input,output,40000);assertArrayEquals(bytes.copyOf(40000),output.toByteArray());assertEquals(30000,input.available());assertThrows(EOFException::class.java){TodoBlobs.copy(ByteArrayInputStream(bytes),ByteArrayOutputStream(),70001)}}
 @Test fun cancelledGenerationStopsBeforeNextChunk(){var guards=0;val output=ByteArrayOutputStream();assertThrows(IllegalStateException::class.java){TodoBlobs.copy(ByteArrayInputStream(ByteArray(200000)),output,200000){check(++guards<2)}};assertEquals(65536,output.size())}
 @Test fun partialHashMatchesWirePrefix(){val file=File.createTempFile("todo-prefix-",".bin");try{val bytes=ByteArray(123456){(it*11).toByte()};file.writeBytes(bytes);val expected=MessageDigest.getInstance("SHA-256").digest(bytes.copyOf(65535)).joinToString(""){"%02x".format(it)};assertEquals(expected,TodoBlobs.hash(file,65535));assertThrows(EOFException::class.java){TodoBlobs.hash(file,123457)}}finally{file.delete()}}
}
