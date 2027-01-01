package dev.mori
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
@RunWith(AndroidJUnit4::class)
class TransportDeviceTest {
 @Test fun android16KeystoreAndTlsToWindows(){
  val instrumentation=InstrumentationRegistry.getInstrumentation()
  val uri=instrumentation.context.assets.open("interop-pair.txt").bufferedReader().use{it.readText()}
  val context=instrumentation.targetContext
  try {
   Bridge.save(context,uri)
   val config=Bridge.config(context).copy(host="10.0.2.2",port=32649)
   assertEquals("pong",Transport.send(config,"","",false,ping=true))
   val code=(100000+java.security.SecureRandom().nextInt(900000)).toString()
   assertEquals("accepted",Transport.send(config,code,"Android16模拟器",true))
   try{Transport.send(config.copy(token="EF".repeat(32)),"","",false,ping=true);fail("Invalid token accepted")}catch(e:BridgeFailure){assertEquals("AUTH_REJECTED",e.code)}
   try{Transport.send(config.copy(pin="00".repeat(32)),"","",false,ping=true);fail("Invalid certificate accepted")}catch(e:javax.net.ssl.SSLException){}
  }finally{Bridge.forget(context)}
 }
}
