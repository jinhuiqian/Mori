package dev.mori
import org.junit.Test
import org.junit.Assert.*
import java.io.IOException
class ReceiveErrorsTest {
 @Test fun onlyNetworkIoIsTransient(){assertTrue(ReceiveErrors.transient(IOException("closed"),"network"));assertFalse(ReceiveErrors.transient(IOException("write failed"),"storage"))}
 @Test fun outOfSpaceNeverLoopsAsNetwork(){val failure=IOException("write failed",IOException("ENOSPC"));assertEquals("file_space",ReceiveErrors.code(failure));assertFalse(ReceiveErrors.transient(failure,"network"))}
 @Test fun permissionAndHashAreActionable(){assertEquals("file_permission",ReceiveErrors.code(SecurityException()));assertEquals("file_hash",ReceiveErrors.code(BridgeFailure("file_hash","bad hash")));assertEquals("file_state",ReceiveErrors.code(BridgeFailure("FILE_STATE","changed")));assertFalse(ReceiveErrors.transient(BridgeFailure("file_hash","bad"),"network"))}
}
