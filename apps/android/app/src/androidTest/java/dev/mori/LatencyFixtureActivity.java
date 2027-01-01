package dev.mori;
import android.app.Activity;import android.os.Bundle;import android.widget.FrameLayout;import android.widget.TextView;import android.view.Gravity;
public class LatencyFixtureActivity extends Activity {
 @Override public void onCreate(Bundle state){super.onCreate(state);FrameLayout root=new FrameLayout(this);root.setContentDescription("latency-surface");root.setBackgroundColor(0xff2466e8);final boolean[] red={false};root.setOnClickListener(v->{red[0]=!red[0];root.setBackgroundColor(red[0]?0xffe52e2e:0xff2466e8);});TextView label=new TextView(this);label.setText("Mori response fixture");label.setTextColor(-1);label.setTextSize(24);root.addView(label,new FrameLayout.LayoutParams(-2,-2,Gravity.CENTER));setContentView(root);}
}
