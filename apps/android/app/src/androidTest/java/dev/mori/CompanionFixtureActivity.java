package dev.mori;
import android.app.Activity;import android.os.Bundle;import android.content.*;import android.view.*;import android.widget.*;
public class CompanionFixtureActivity extends Activity {
 @Override public void onCreate(Bundle state){super.onCreate(state);FrameLayout root=new FrameLayout(this);root.setBackgroundColor(0xfff3f5fa);if(getIntent().getBooleanExtra("animate",false))root.addView(new MotionScene(this),new FrameLayout.LayoutParams(-1,-1));TextView title=new TextView(this);title.setText("互通测试页面");title.setTextSize(24);title.setTextColor(0xff171719);FrameLayout.LayoutParams tp=new FrameLayout.LayoutParams(-2,-2,Gravity.TOP|Gravity.CENTER_HORIZONTAL);tp.topMargin=120;root.addView(title,tp);
  Button copy=new Button(this);copy.setText("复制");copy.setOnClickListener(v->((ClipboardManager)getSystemService(CLIPBOARD_SERVICE)).setPrimaryClip(ClipData.newPlainText("test","外部复制验证 · 68152")));FrameLayout.LayoutParams cp=new FrameLayout.LayoutParams(300,140,Gravity.TOP|Gravity.CENTER_HORIZONTAL);cp.topMargin=250;root.addView(copy,cp);
  Button tap=new Button(this);tap.setText("点击 0");final int[] count={0};tap.setOnClickListener(v->tap.setText("点击 "+(++count[0])));final int[] holds={0};tap.setOnLongClickListener(v->{tap.setText("长按 "+(++holds[0]));return true;});root.addView(tap,new FrameLayout.LayoutParams(300,140,Gravity.CENTER));
  EditText input=new EditText(this);input.setHint("电脑输入目标");input.setSingleLine(true);FrameLayout.LayoutParams ip=new FrameLayout.LayoutParams(-1,160,Gravity.BOTTOM);ip.bottomMargin=150;ip.leftMargin=30;ip.rightMargin=30;root.addView(input,ip);
  final float[] down={0};root.setOnTouchListener((v,e)->{if(e.getAction()==MotionEvent.ACTION_DOWN){down[0]=e.getY();title.setText("触控按下");return true;}if(e.getAction()==MotionEvent.ACTION_MOVE){title.setText("触控移动");return true;}if(e.getAction()==MotionEvent.ACTION_UP){title.setText("触控抬起");return true;}return true;});setContentView(root);
 }
 static final class MotionScene extends View implements Runnable {
  final android.graphics.Paint paint=new android.graphics.Paint(3);long frame;boolean running;
  MotionScene(android.content.Context c){super(c);}
  @Override public void onWindowFocusChanged(boolean focused){super.onWindowFocusChanged(focused);running=focused;removeCallbacks(this);if(focused)post(this);}
  @Override protected void onDetachedFromWindow(){running=false;removeCallbacks(this);super.onDetachedFromWindow();}
  public void run(){if(!running)return;frame++;invalidate();postOnAnimation(this);}
  @Override protected void onDraw(android.graphics.Canvas c){super.onDraw(c);paint.setTextSize(34);paint.setColor(0xff334155);for(int i=0;i<7;i++)c.drawText("Mori 清晰度 0123456789",36,600+i*58,paint);paint.setColor(0xff087aff);float x=(frame*9)%Math.max(1,getWidth()-80);c.drawRoundRect(x,Math.max(1100,getHeight()*.63f),x+75,Math.max(1150,getHeight()*.63f+50),14,14,paint);paint.setStrokeWidth(1);paint.setColor(0xff718096);for(int i=0;i<40;i++)c.drawLine(40+i*5,1000,40+i*5,1070,paint);}
 }

}
