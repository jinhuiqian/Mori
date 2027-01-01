package dev.mori

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhoneContentActionTest {
    @Test fun acceptsOnlyShelfWebLinks() {
        assertFalse(PhoneContentAction.valid("dial", "+8613800001234"))
        assertTrue(PhoneContentAction.valid("web", "https://example.com/a?q=1"))
        assertFalse(PhoneContentAction.valid("dial", "*12345678#"))
        assertFalse(PhoneContentAction.valid("web", "intent://example.com"))
        assertFalse(PhoneContentAction.valid("web", "https://user@example.com"))
        assertFalse(PhoneContentAction.valid("call", "13800001234"))
    }
}
