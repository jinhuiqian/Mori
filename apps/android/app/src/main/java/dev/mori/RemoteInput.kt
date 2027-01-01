package dev.mori

import android.accessibilityservice.InputMethod
import android.os.Build
import android.os.SystemClock
import android.text.InputType
import android.view.KeyEvent
import android.view.inputmethod.EditorInfo
import org.json.JSONObject
import java.util.UUID

internal data class RemoteInputState(val token:String="",val ready:Boolean=false,val reason:String="no_editor")

/** Uses the editor's own InputConnection. It does not mirror or read the editor text. */
@android.annotation.TargetApi(33)
internal class RemoteInput(private val service:MoriAccessibilityService):InputMethod(service){
    @Volatile var state=RemoteInputState()
        private set
    private var token=""
    override fun onStartInput(attribute:EditorInfo,restarting:Boolean){
        if(!restarting||token.isEmpty())token=UUID.randomUUID().toString()
        refresh()
    }
    override fun onFinishInput(){token="";state=RemoteInputState()}
    fun revokeLease(){token="";state=RemoteInputState(reason="not_available")}
    fun resetLease(){token=if(currentInputStarted)UUID.randomUUID().toString()else"";refresh()}
    fun refresh(){
        val info=currentInputEditorInfo
        val reason=when{!currentInputStarted||info==null||currentInputConnection==null->"no_editor";password(info)->"protected_editor";info.inputType==InputType.TYPE_NULL->"unsupported_editor";else->"ready"}
        if(reason=="ready"&&token.isEmpty())token=UUID.randomUUID().toString()
        state=RemoteInputState(token,reason=="ready",reason)
    }
    private fun password(info:EditorInfo):Boolean{
        val type=info.inputType;val cls=type and InputType.TYPE_MASK_CLASS;val variation=type and InputType.TYPE_MASK_VARIATION
        return (cls==InputType.TYPE_CLASS_TEXT&&variation in listOf(InputType.TYPE_TEXT_VARIATION_PASSWORD,InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD))||(cls==InputType.TYPE_CLASS_NUMBER&&variation==InputType.TYPE_NUMBER_VARIATION_PASSWORD)
    }
    fun execute(command:JSONObject):String{
        refresh()
        if(command.optString("inputToken")!=state.token||!state.ready)return if(!state.ready)state.reason else "editor_changed"
        val connection=currentInputConnection?:return "no_editor"
        return try{
            when(command.optString("op")){
                "commit"->{val value=command.optString("text");if(value.isEmpty()||value.length>4096||value.contains('\u0000'))return "invalid_text";connection.commitText(value,1,null)}
                "select_all"->connection.performContextMenuAction(android.R.id.selectAll)
                "enter"->{val info=currentInputEditorInfo?:return "no_editor";val action=info.imeOptions and EditorInfo.IME_MASK_ACTION;val newline=command.optBoolean("shift")||info.imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION!=0||action in listOf(EditorInfo.IME_ACTION_NONE,EditorInfo.IME_ACTION_UNSPECIFIED);if(newline)connection.commitText("\n",1,null)else connection.performEditorAction(action)}
                "key"->{val key=when(command.optString("key")){"backspace"->KeyEvent.KEYCODE_DEL;"delete"->KeyEvent.KEYCODE_FORWARD_DEL;"left"->KeyEvent.KEYCODE_DPAD_LEFT;"right"->KeyEvent.KEYCODE_DPAD_RIGHT;"up"->KeyEvent.KEYCODE_DPAD_UP;"down"->KeyEvent.KEYCODE_DPAD_DOWN;"home"->KeyEvent.KEYCODE_MOVE_HOME;"end"->KeyEvent.KEYCODE_MOVE_END;"tab"->KeyEvent.KEYCODE_TAB;else->return "unsupported_key"};val meta=(if(command.optBoolean("shift"))KeyEvent.META_SHIFT_ON else 0) or (if(command.optBoolean("ctrl"))KeyEvent.META_CTRL_ON else 0);val now=SystemClock.uptimeMillis();for(action in intArrayOf(KeyEvent.ACTION_DOWN,KeyEvent.ACTION_UP))connection.sendKeyEvent(KeyEvent(now,now,action,key,0,meta,android.view.KeyCharacterMap.VIRTUAL_KEYBOARD,0,KeyEvent.FLAG_SOFT_KEYBOARD or KeyEvent.FLAG_KEEP_TOUCH_MODE))}
                else->return "unsupported_key"
            }
            "submitted"
        }catch(_:Exception){"unsupported_editor"}
    }
}
