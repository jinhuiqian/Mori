package dev.mori
import org.junit.Test
import org.junit.Assert.*
class SelfCheckTest {
 class Fake:CheckBackend<String>{var findCalls=0;var sends=0;var findFailure:Exception?=null;var identityFailure:Exception?=null;var sendFailure:Exception?=null;var peers=listOf("trusted");override fun discover():List<String>{findCalls++;findFailure?.let{throw it};return peers};override fun authenticate(peer:String){identityFailure?.let{throw it}};override fun send(peer:String){sends++;sendFailure?.let{throw it}}}
 private fun run(fake:Fake)=SelfCheckEngine.run(fake){}
 @Test fun ackRequiresHumanConfirmation(){val f=Fake();val result=run(f);assertEquals(1,f.findCalls);assertEquals(1,f.sends);assertTrue(result.awaiting);assertFalse(result.passed);assertFalse(result.running);assertTrue(result.confirm(true).passed)}
 @Test fun notSeenDoesNotClaimNetworkFailure(){val r=run(Fake()).confirm(false);assertEquals(CheckMark.PASS,r.rows[2].mark);assertEquals(CheckMark.FAIL,r.rows[3].mark);assertFalse(r.passed);assertEquals(CheckAction.DESKTOP,r.action)}
 @Test fun earlyConfirmationCannotPass(){assertFalse(CheckResult().confirm(true).passed)}
 @Test fun discoveryFailureStopsSending(){val f=Fake();f.peers=emptyList();val r=run(f);assertEquals(CheckMark.FAIL,r.rows[0].mark);assertEquals(CheckMark.PENDING,r.rows[1].mark);assertEquals(0,f.sends)}
 @Test fun wifiRepairRemainsSpecific(){val f=Fake();f.findFailure=CheckIssue("请连接 Wi-Fi",CheckAction.WIFI);val r=run(f);assertEquals(CheckAction.WIFI,r.action);assertEquals("请连接 Wi-Fi",r.rows[0].detail)}
 @Test fun identityFailureNeverSends(){val f=Fake();f.identityFailure=CheckIssue("证书不符",CheckAction.PAIR);val r=run(f);assertEquals(CheckMark.FAIL,r.rows[1].mark);assertEquals(0,f.sends);assertEquals(CheckAction.PAIR,r.action)}
 @Test fun noAckIsNotAwaitingVisibility(){val f=Fake();f.sendFailure=CheckIssue("电脑未确认",CheckAction.RETRY);val r=run(f);assertEquals(CheckMark.FAIL,r.rows[2].mark);assertFalse(r.awaiting)}
 @Test fun errorDetailsDoNotLeakExceptions(){val f=Fake();f.findFailure=Exception("secret-token-host");val r=run(f);assertFalse(r.report().contains("secret-token-host"))}
 @Test fun cancelBeforeDeliveryCannotSend(){val f=Fake();var active=true;try{SelfCheckEngine.run(f,{active}){if(it.rows[1].mark==CheckMark.PASS)active=false};fail("cancel ignored")}catch(_:java.util.concurrent.CancellationException){};assertEquals(0,f.sends)}
 @Test fun freshRunDoesNotRetainPreviousFailure(){val f=Fake();f.findFailure=CheckIssue("offline",CheckAction.RETRY);assertFalse(run(f).awaiting);f.findFailure=null;assertTrue(run(f).awaiting)}
}
