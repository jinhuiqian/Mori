//! The authenticated companion authorizes one short-lived desktop invitation.
//! Neither the audio socket nor an old TLS session can grant video or input.
use super::*;
use crate::mirror::{
    session::{wall, Session},
    sound, window,
};
fn limits(kind: u32, audio: bool) -> Option<usize> {
    if audio {
        return match kind {
            0 => Some(256),
            1 => Some(3840),
            _ => None,
        };
    }
    Some(match kind {
        0 => 0,
        1 => 4096,
        2 => 65536,
        3 | 4 => 8 << 20,
        5 => 1024,
        6 => 16384,
        7 => 2048,
        8 => 1,
        _ => return None,
    })
}
fn header(v: &[u8; 16], audio: bool) -> io::Result<(u32, usize, i64)> {
    let n = u32::from_be_bytes(v[..4].try_into().unwrap()) as usize;
    let kind = u32::from_be_bytes(v[4..8].try_into().unwrap());
    let pts = i64::from_be_bytes(v[8..].try_into().unwrap());
    if n > limits(kind, audio).ok_or_else(bad)?
        || n == 0 && (audio || kind != 0)
        || audio && kind == 1 && n % 4 != 0
        || !(0..=10_000_000_000_000_000).contains(&pts)
    {
        return Err(bad());
    }
    Ok((kind, n, pts))
}
fn commands(c: &mut Channel, s: &Session) -> io::Result<()> {
    for _ in 0..65 {
        let Some(v) = s.state.lock().map_err(|_| bad())?.output() else {
            break;
        };
        if !s.alive() {
            return Err(closed());
        }
        send(c, &v)?;
    }
    Ok(())
}
fn receive(c: &mut Channel, s: &Session, buf: &mut [u8], ping: &mut Instant) -> io::Result<()> {
    let mut offset = 0;
    let start = Instant::now();
    while offset < buf.len() {
        if !s.alive() || start.elapsed() > Duration::from_secs(12) {
            return Err(closed());
        }
        if ping.elapsed() >= Duration::from_secs(5) {
            s.state.lock().map_err(|_| bad())?.heartbeat();
            *ping = Instant::now();
        }
        commands(c, s)?;
        match c.read(&mut buf[offset..]) {
            Ok(0) => return Err(closed()),
            Ok(n) => offset += n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
fn video_loop(g: &Arc<Gate>, c: &mut Channel, screen: &Arc<Session>) -> io::Result<()> {
    let now = wall();
    send(
        c,
        &json!({"ok":true,"reason":"video_ready","screenSuspend":true,"keyboard":true,
        "pipelineTelemetry":true,"audioEnabled":false,"audioSession":screen.audio_id,"mode":"detail",
        "serverReceivedAt":now,"serverTime":wall()}),
    )?;
    c.get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(12)))?;
    let mut ping = Instant::now();
    let mut started = false;
    while screen.alive() && g.live() {
        let mut h = [0u8; 16];
        receive(c, screen, &mut h, &mut ping)?;
        let (kind, n, pts) = header(&h, false)?;
        let mut data = vec![0; n];
        receive(c, screen, &mut data, &mut ping)?;
        if !g.live() || !screen.alive() {
            break;
        }
        screen.receive(kind, pts, data).map_err(|_| bad())?;
        if kind == 1 && !started {
            window::spawn(screen.clone(), g.memory.clone())?;
            started = true;
        }
    }
    Ok(())
}
pub(super) fn video(g: &Arc<Gate>, c: &mut Channel, lease: (i64, String)) -> io::Result<()> {
    let session = {
        let mut invitations = g.cast.lock().map_err(|_| bad())?;
        if g.live() && g.connected.load(Ordering::Acquire) {
            invitations.claim(lease)
        } else {
            None
        }
    };
    let Some(screen) = session else {
        return send(c, &json!({"ok":false,"reason":"mirror_invite_required"}));
    };
    g.changed();
    let result = video_loop(g, c, &screen);
    let failed = result.is_err() && screen.alive() && screen.hwnd.load(Ordering::Acquire) == 0;
    screen.end();
    if let Ok(mut invitations) = g.cast.lock() {
        invitations.finish(&screen, failed)
    }
    g.changed();
    result
}
struct AudioLease(Arc<Session>);
impl Drop for AudioLease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.sound_signal = false;
            state.sound_status = "disconnected".into();
        }
        self.0.audio_claimed.store(false, Ordering::Release);
        if self.0.alive() {
            self.0.wake()
        }
    }
}
pub(super) fn audio(g: &Arc<Gate>, c: &mut Channel) -> io::Result<()> {
    let hello = read(c, 4096)?;
    let key = hello["session"].as_str().unwrap_or_default();
    let Some(clock) = hello["clockBase"]
        .as_i64()
        .filter(|v| (0..=4_102_444_800_000).contains(v))
    else {
        return Err(bad());
    };
    if hello["rate"] != 48000 || hello["channels"] != 2 || hello["bits"] != 16 {
        return Err(bad());
    }
    let screen = g.cast.lock().map_err(|_| bad())?.audio(key);
    let Some(screen) = screen else {
        return send(c, &json!({"ok":false,"reason":"audio_session"}));
    };
    let _claim = AudioLease(screen.clone());
    send(c, &json!({"ok":true,"reason":"audio_ready"}))?;
    c.get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut device = None;
    let mut last = -1;
    let mut heard: Option<std::time::Instant> = None;
    while g.live() && screen.alive() {
        let mut h = [0; 16];
        c.read_exact(&mut h)?;
        let (kind, n, pts) = header(&h, true)?;
        let mut data = [0; 3840];
        c.read_exact(&mut data[..n])?;
        if !g.live() || !screen.alive() {
            break;
        }
        let mut state = screen.state.lock().map_err(|_| bad())?;
        if kind == 0 {
            let v: Value = serde_json::from_slice(&data[..n]).map_err(|_| bad())?;
            let status = v["state"]
                .as_str()
                .filter(|v| {
                    matches!(
                        *v,
                        "capturing" | "permission" | "paused" | "muted" | "unavailable"
                    )
                })
                .ok_or_else(bad)?;
            if status != state.sound_status {
                state.sound_status = status.into();
                screen.wake()
            }
            if status != "capturing" {
                state.sound_signal = false;
                heard = None;
                device = None
            }
            continue;
        }
        let active = state.audio && !state.paused && state.suspended == 0 && state.displayed > 0;
        if !active {
            heard = None;
            state.sound_signal = false;
            drop(state);
            device = None;
            continue;
        }
        if pts <= last || !(-1000..=200).contains(&(wall() - clock - pts / 1000)) {
            continue;
        }
        // Only keep the presence of a recent signal on this already
        // authorised audio stream. No capture, extra stream or sample cache.
        if data[..n]
            .chunks_exact(2)
            .any(|q| i16::from_le_bytes([q[0], q[1]]).unsigned_abs() > 32)
        {
            heard = Some(std::time::Instant::now())
        }
        let signal = heard.is_some_and(|t| t.elapsed() < Duration::from_millis(900));
        if state.sound_signal != signal {
            state.sound_signal = signal;
            screen.wake()
        }
        let volume = state.volume;
        drop(state);
        last = pts;
        if device.is_none() {
            device = sound::Output::open()
        }
        if let Some(player) = &mut device {
            player.push(&data[..n], volume)
        }
    }
    Ok(())
}
