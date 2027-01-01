package dev.mori.updateharness;
import android.content.*;import androidx.test.ext.junit.runners.AndroidJUnit4;import androidx.test.platform.app.InstrumentationRegistry;import androidx.test.uiautomator.*;import org.junit.*;import org.junit.runner.RunWith;import static org.junit.Assert.*;
@RunWith(AndroidJUnit4.class) public class OpenAfterUpdateTest {
 @Test public void realUpdateOpenReturnsToHome() throws Exception {
  Context c=InstrumentationRegistry.getInstrumentation().getTargetContext();UiDevice d=UiDevice.getInstance(InstrumentationRegistry.getInstrumentation());d.wakeUp();d.executeShellCommand("wm dismiss-keyguard");d.pressHome();Intent launch=c.getPackageManager().getLaunchIntentForPackage("dev.mori");assertNotNull(launch);c.startActivity(launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK|Intent.FLAG_ACTIVITY_CLEAR_TASK));
  UiObject2 settings=d.wait(Until.findObject(By.desc("设置")),10000);assertNotNull("Home settings button",settings);settings.click();UiObject2 update=d.wait(Until.findObject(By.text("软件更新")),6000);assertNotNull(update);update.click();UiObject2 install=d.wait(Until.findObject(By.text("继续安装")),15000);assertNotNull("Real update page install button",install);install.click();
  UiObject2 confirm=null;long deadline=System.currentTimeMillis()+30000;
  while(System.currentTimeMillis()<deadline){UiObject2 once=d.findObject(By.res("android:id/button_once"));if(once!=null){assertTrue("Expected package installer chooser",d.hasObject(By.textContains("Package installer")));once.click();Thread.sleep(300);}confirm=d.findObject(By.res("android:id/button1"));if(confirm!=null)break;Thread.sleep(200);}
  assertNotNull("System confirmation",confirm);assertTrue("Unexpected confirmation: "+confirm.getText(),confirm.getText().matches("(?i)(update|install|更新|安装)"));confirm.click();
  assertTrue("Installed",d.wait(Until.hasObject(By.textContains("App installed")),30000)||d.hasObject(By.textContains("已安装")));
  UiObject2 open=d.wait(Until.findObject(By.text(java.util.regex.Pattern.compile("(?i)(open|打开)"))),5000);assertNotNull("Installer Open button",open);assertTrue(open.isEnabled());open.click();
  assertTrue("Open must foreground app without a second launch",d.wait(Until.hasObject(By.pkg("dev.mori")),10000));assertNotNull("Home visible",d.wait(Until.findObject(By.desc("设置")),5000));assertEquals(Long.parseLong(InstrumentationRegistry.getArguments().getString("expectedVersion","56")),c.getPackageManager().getPackageInfo("dev.mori",0).getLongVersionCode());d.takeScreenshot(new java.io.File(c.getExternalFilesDir(null),"installer-open-home.png"));
 }
}