package dev.mori
import org.junit.Test
import org.junit.Assert.*
class PointerCoordinatesTest {
 @Test fun screenEdgesStayInsidePhysicalPixels(){assertEquals(0f,screenPixel(0.0,1260),0f);assertEquals(1259f,screenPixel(1.0,1260),0f);assertEquals(2799f,screenPixel(1.0,2800),0f);assertEquals(630f,screenPixel(.5,1260),0f);assertEquals(0f,screenPixel(1.0,1),0f)}
 @Test fun allValidCoordinatesStayInRange(){for(w in listOf(1,720,1260,2800))for(i in 0..100){val p=screenPixel(i/100.0,w);assertTrue(p>=0&&p<=w-1)}}
 @Test fun malformedCoordinatesAreRejected(){for(v in listOf(Double.NaN,Double.POSITIVE_INFINITY,-.1,1.1))try{screenPixel(v,1260);fail("invalid coordinate accepted")}catch(_:IllegalArgumentException){}}
}
