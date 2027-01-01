package dev.mori.updateharness;
import android.content.Context;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import androidx.test.uiautomator.*;
import org.junit.Test;
import org.junit.runner.RunWith;
import static org.junit.Assert.*;
@RunWith(AndroidJUnit4.class)
public class PackageConfirmationTest {
 @Test public void installerParsesAndInstallsPackage() throws Exception {
  Context c=InstrumentationRegistry.getInstrumentation().getTargetContext();
  UiDevice d=UiDevice.getInstance(InstrumentationRegistry.getInstrumentation());
  UiObject2 chooser=d.wait(Until.findObject(By.text("Package installer")),2000); if(chooser!=null)chooser.click(); {UiObject2 once=d.wait(Until.findObject(By.res("android:id/button_once")),2000);if(once!=null)once.click();}
  UiObject2 confirm=d.wait(Until.findObject(By.res("android:id/button1")),15000);
  assertNotNull("Missing system install confirmation",confirm);
  String label=confirm.getText();
  assertTrue("Unexpected installer button: "+label,"Install".equalsIgnoreCase(label)||"Update".equalsIgnoreCase(label)||"安装".equals(label)||"更新".equals(label));
  confirm.click();
  assertTrue("System installer did not complete successfully",d.wait(Until.hasObject(By.textContains("App installed")),25000)||d.hasObject(By.textContains("已安装")));
  assertEquals(23,c.getPackageManager().getPackageInfo("dev.mori",0).getLongVersionCode());
 }
}
