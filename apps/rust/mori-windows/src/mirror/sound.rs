//! Output starts only after the desktop user enables audio and the phone
//! grants capture. Buffer addresses remain stable until waveOut releases them.
use std::{
    collections::VecDeque,
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::Media::Audio::*;
const HEADER: u32 = size_of::<WAVEHDR>() as u32;
struct Block {
    head: Box<WAVEHDR>,
    _pcm: Vec<i16>,
}
pub struct Output {
    device: HWAVEOUT,
    pending: VecDeque<Block>,
}
impl Output {
    pub fn open() -> Option<Self> {
        unsafe {
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: 48000,
                nAvgBytesPerSec: 192000,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut device = null_mut();
            if waveOutOpen(&mut device, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) != 0 {
                return None;
            }
            Some(Self {
                device,
                pending: VecDeque::new(),
            })
        }
    }
    fn trim(&mut self) {
        while let Some(first) = self.pending.front_mut() {
            if unsafe { waveOutUnprepareHeader(self.device, &mut *first.head, HEADER) } != 0 {
                break;
            }
            self.pending.pop_front();
        }
    }
    pub fn push(&mut self, bytes: &[u8], volume: u8) {
        if bytes.is_empty() || bytes.len() > 3840 || bytes.len() % 4 != 0 {
            return;
        }
        self.trim();
        if self.pending.len() >= 5 {
            unsafe {
                waveOutReset(self.device);
            }
            self.trim();
            if !self.pending.is_empty() {
                return;
            }
        }
        let mut pcm: Vec<i16> = bytes
            .chunks_exact(2)
            .map(|v| {
                (i16::from_le_bytes([v[0], v[1]]) as i32 * volume.min(100) as i32 / 100) as i16
            })
            .collect();
        unsafe {
            let mut head: Box<WAVEHDR> = Box::new(zeroed());
            head.lpData = pcm.as_mut_ptr().cast();
            head.dwBufferLength = bytes.len() as u32;
            if waveOutPrepareHeader(self.device, &mut *head, HEADER) != 0 {
                return;
            }
            let _ = waveOutWrite(self.device, &mut *head, HEADER);
            self.pending.push_back(Block { head, _pcm: pcm });
        }
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            waveOutReset(self.device);
            self.trim();
            waveOutClose(self.device);
            // A misbehaving audio driver may keep ownership after reset.
            for block in self.pending.drain(..) {
                std::mem::forget(block)
            }
        }
    }
}
