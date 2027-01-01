package dev.mori
enum class CheckStep(val label:String){DISCOVERY("发现已配对电脑"),IDENTITY("校验电脑身份"),DELIVERY("发送测试消息"),VISIBLE("确认电脑弹窗")}
enum class CheckMark(val label:String){PENDING("未执行"),RUNNING("进行中"),PASS("通过"),FAIL("未通过"),WAITING("待确认")}
enum class CheckAction{NONE,WIFI,PAIR,DESKTOP,RETRY}
data class CheckRow(val step:CheckStep,val mark:CheckMark=CheckMark.PENDING,val detail:String="")
data class CheckResult(val rows:List<CheckRow> = CheckStep.entries.map{CheckRow(it)},val running:Boolean=false,val action:CheckAction=CheckAction.NONE,val cancelled:Boolean=false){
 val awaiting get()=rows.last().mark==CheckMark.WAITING
 val passed get()=rows.all{it.mark==CheckMark.PASS}
 fun row(step:CheckStep,mark:CheckMark,detail:String,action:CheckAction=CheckAction.NONE)=copy(rows=rows.map{if(it.step==step)CheckRow(step,mark,detail)else it},action=action)
 fun confirm(seen:Boolean):CheckResult {if(!awaiting)return this;return row(CheckStep.VISIBLE,if(seen)CheckMark.PASS else CheckMark.FAIL,if(seen)"你已确认看到测试弹窗。" else "电脑已接收，但你没有看到弹窗。请解锁电脑并查看任务栏，再重新自检。",if(seen)CheckAction.NONE else CheckAction.DESKTOP)}
 fun report()="Mori 自检\n"+rows.joinToString("\n"){"${it.step.label}：${it.mark.label} · ${it.detail}"}+if(cancelled)"\n自检已取消。" else ""
}
class CheckIssue(val detail:String,val action:CheckAction):Exception(detail)
interface CheckBackend<P> {fun discover():List<P>;fun authenticate(peer:P);fun send(peer:P)}
object SelfCheckEngine {
 fun <P> run(backend:CheckBackend<P>,active:()->Boolean={true},emit:(CheckResult)->Unit):CheckResult {
  var state=CheckResult(running=true);var step=CheckStep.DISCOVERY
  fun guard(){if(!active())throw java.util.concurrent.CancellationException()}
  fun update(mark:CheckMark,detail:String){guard();state=state.row(step,mark,detail);emit(state)}
  try{
   update(CheckMark.RUNNING,"主动查找局域网，不使用固定地址跳过发现。")
   val peers=backend.discover();guard();if(peers.isEmpty())throw CheckIssue("没有收到已配对电脑的发现响应。请保持两端同网，并在电脑的高级设置中允许本地网络连接。",CheckAction.DESKTOP)
   update(CheckMark.PASS,"已收到带配对证明的发现响应。")
   step=CheckStep.IDENTITY;update(CheckMark.RUNNING,"正在校验原证书和配对凭据。")
   var trusted:P?=null;var failure:CheckIssue?=null
   for(peer in peers.take(4)){guard();try{backend.authenticate(peer);guard();trusted=peer;break}catch(e:CheckIssue){failure=e}}
   val peer=trusted?:throw (failure?:CheckIssue("没有电脑通过原身份校验。自检未发送测试消息。",CheckAction.PAIR))
   update(CheckMark.PASS,"原证书与配对凭据均已确认，现有配对保持不变。")
   step=CheckStep.DELIVERY;update(CheckMark.RUNNING,"请查看电脑任务栏，即将显示一条模拟消息。")
   backend.send(peer);guard();update(CheckMark.PASS,"电脑已确认接收；这不代表你已经看见弹窗。")
   step=CheckStep.VISIBLE;state=state.row(step,CheckMark.WAITING,"电脑任务栏是否显示了模拟消息？").copy(running=false);emit(state);return state
  }catch(e:java.util.concurrent.CancellationException){throw e}catch(e:Exception){
   guard();val issue=e as? CheckIssue?:CheckIssue("这一环节未完成，请重试；若持续失败，请复制自检结果。",CheckAction.RETRY)
   state=state.row(step,CheckMark.FAIL,issue.detail,issue.action).copy(running=false);emit(state);return state
  }
 }
}
