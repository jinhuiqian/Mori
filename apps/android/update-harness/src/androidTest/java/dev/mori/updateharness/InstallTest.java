package dev.mori.updateharness;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import androidx.test.uiautomator.*;
import org.junit.Test;
import org.junit.runner.RunWith;
import static org.junit.Assert.*;
@RunWith(AndroidJUnit4.class)
public class InstallTest {
 @Test public void userConfirmedSelfUpdatePreservesPermissions() throws Exception {
  Context c=InstrumentationRegistry.getInstrumentation().getTargetContext();UiDevice d=UiDevice.getInstance(InstrumentationRegistry.getInstrumentation());
  assertEquals(5,c.getPackageManager().getPackageInfo("dev.mori",0).getLongVersionCode());
  d.executeShellCommand("am force-stop dev.mori");d.executeShellCommand("am force-stop com.android.settings");d.pressHome();Intent launch=c.getPackageManager().getLaunchIntentForPackage("dev.mori");assertNotNull(launch);c.startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_CLEAR_TASK));
  UiObject2 entry=d.wait(Until.findObject(By.text("检查软件更新")),3000);if(entry==null)entry=d.wait(Until.findObject(By.textStartsWith("发现新版本 ")),8000);assertNotNull("Missing update entry",entry);entry.click();
  UiObject2 install=d.wait(Until.findObject(By.text("继续安装")),10000);if(install==null)install=d.wait(Until.findObject(By.text("下载并安装")),5000);assertNotNull("Missing install action",install);install.click();
  UiObject2 toggle=d.wait(Until.findObject(By.res("android:id/switch_widget")),5000);if(toggle==null)toggle=d.wait(Until.findObject(By.pkg("com.android.settings").checkable(true)),5000);
  if(toggle!=null){if(!toggle.isChecked())toggle.click();d.pressBack();}
  UiObject2 confirm=d.wait(Until.findObject(By.res("android:id/button1")),15000);assertNotNull("Missing Android install confirmation",confirm);confirm.click();
  long deadline=System.currentTimeMillis()+30000;boolean upgraded=false;while(System.currentTimeMillis()<deadline){if(c.getPackageManager().getPackageInfo("dev.mori",0).getLongVersionCode()==6){upgraded=true;break;}Thread.sleep(250);}
  assertTrue("Package was not upgraded",upgraded);
  assertEquals(PackageManager.PERMISSION_GRANTED,c.getPackageManager().checkPermission("android.permission.RECEIVE_SMS","dev.mori"));
  c.startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_CLEAR_TASK));
  assertTrue("Pairing not retained",d.wait(Until.hasObject(By.text("已保存电脑")),8000)||d.hasObject(By.text("已连接电脑")));
  d.takeScreenshot(new java.io.File(c.getExternalFilesDir(null),"updated.png"));
 }
}
