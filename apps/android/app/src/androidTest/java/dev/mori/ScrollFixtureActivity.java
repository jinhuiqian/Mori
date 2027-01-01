package dev.mori;
import android.app.Activity;import android.os.Bundle;import android.widget.*;
public class ScrollFixtureActivity extends Activity {
 @Override public void onCreate(Bundle state){super.onCreate(state);LinearLayout root=new LinearLayout(this);root.setOrientation(1);root.setPadding(0,140,0,120);TextView count=new TextView(this);count.setContentDescription("scroll-position");count.setText("0");root.addView(count);ScrollView scroll=new ScrollView(this);LinearLayout list=new LinearLayout(this);list.setOrientation(1);for(int i=0;i<60;i++){TextView row=new TextView(this);row.setText("文件 "+i);row.setTextSize(24);row.setPadding(32,40,32,40);list.addView(row);}scroll.addView(list);scroll.setOnScrollChangeListener((v,x,y,ox,oy)->count.setText(Integer.toString(y)));root.addView(scroll,new LinearLayout.LayoutParams(-1,0,1));setContentView(root);}
}
