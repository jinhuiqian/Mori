package dev.mori;
import android.app.Activity;
import android.os.Bundle;
import android.text.InputType;
import android.view.inputmethod.EditorInfo;
import android.widget.*;

public class InputFixtureActivity extends Activity {
 @Override public void onCreate(Bundle state){super.onCreate(state);
  LinearLayout root=new LinearLayout(this);root.setOrientation(LinearLayout.VERTICAL);root.setPadding(32,32,32,32);root.setBackgroundColor(0xfff3f5fa);
  TextView title=new TextView(this);title.setText("键盘输入测试");title.setTextColor(0xff171719);title.setTextSize(22);root.addView(title);
  EditText multi=new EditText(this);multi.setId(1001);multi.setContentDescription("multi-input");multi.setHint("多行输入");multi.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_FLAG_MULTI_LINE);multi.setImeOptions(EditorInfo.IME_ACTION_NONE);multi.setMinLines(3);root.addView(multi,new LinearLayout.LayoutParams(-1,300));
  EditText search=new EditText(this);search.setId(1002);search.setContentDescription("search-input");search.setHint("搜索输入");search.setSingleLine(true);search.setImeOptions(EditorInfo.IME_ACTION_SEARCH);root.addView(search,new LinearLayout.LayoutParams(-1,180));
  TextView actions=new TextView(this);actions.setText("搜索次数 0");actions.setTextColor(0xff171719);final int[] count={0};search.setOnEditorActionListener((v,id,event)->{if(id==EditorInfo.IME_ACTION_SEARCH){actions.setText("搜索次数 "+(++count[0]));return true;}return false;});root.addView(actions);
  if(!getIntent().getBooleanExtra("visualQa",false)){EditText secret=new EditText(this);secret.setId(1003);secret.setContentDescription("protected-input");secret.setHint("受保护输入");secret.setInputType(InputType.TYPE_CLASS_TEXT|InputType.TYPE_TEXT_VARIATION_PASSWORD);root.addView(secret,new LinearLayout.LayoutParams(-1,180));}
  Button focus=new Button(this);focus.setText("清除输入焦点");focus.setFocusableInTouchMode(true);focus.setOnClickListener(v->focus.requestFocus());root.addView(focus);
  setContentView(root);
 }
}
