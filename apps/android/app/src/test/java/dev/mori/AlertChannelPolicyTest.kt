package dev.mori

import org.junit.Assert.assertEquals
import org.junit.Test

class AlertChannelPolicyTest {
    @Test fun newChannelRequestsBanner(){assertEquals(4,AlertChannelPolicy.importance(null,false))}
    @Test fun oldDefaultIsUpgraded(){assertEquals(4,AlertChannelPolicy.importance(3,false))}
    @Test fun explicitDisabledIsRetained(){assertEquals(0,AlertChannelPolicy.importance(0,false))}
    @Test fun userQuietChoiceIsRetained(){assertEquals(2,AlertChannelPolicy.importance(2,true))}
    @Test fun userDefaultChoiceIsRetained(){assertEquals(3,AlertChannelPolicy.importance(3,true))}
    @Test fun existingHighStaysHigh(){assertEquals(4,AlertChannelPolicy.importance(4,true))}
}
