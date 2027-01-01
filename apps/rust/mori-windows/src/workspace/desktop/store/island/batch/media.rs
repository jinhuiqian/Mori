//! Decode one local track on the shelf worker. No capture devices, temporary
//! frame sequences or external media processes are used.
use super::*;
use crate::capture::gif::Encoder;
use std::io::{BufWriter, Seek, SeekFrom};
use windows::{
    core::{Result as WinResult, GUID, PCWSTR, PROPVARIANT},
    Win32::{Media::MediaFoundation::*, System::Com::*},
};
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const SECOND: i64 = 10_000_000;
const DECODE: &str = "系统无法解码该视频，请检查文件或编码格式。";
const NO_AUDIO: &str = "视频没有可读的音轨。";
const TIME: &str = "请检查视频时长和片段起点。";
struct Platform;
impl Platform {
    fn open() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|_| DECODE)?;
        Ok(Self)
    }
}
impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}
unsafe fn source(path: &Path, gif: bool) -> WinResult<IMFSourceReader> {
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 2)?;
    let attrs = attrs.unwrap();
    if gif {
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?
    }
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    MFCreateSourceReaderFromURL(PCWSTR(name.as_ptr()), &attrs)
}
unsafe fn configure(
    reader: &IMFSourceReader,
    id: u32,
    kind: &GUID,
    format: &GUID,
) -> WinResult<IMFMediaType> {
    reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
    reader.SetStreamSelection(id, true)?;
    let wanted = MFCreateMediaType()?;
    wanted.SetGUID(&MF_MT_MAJOR_TYPE, kind)?;
    wanted.SetGUID(&MF_MT_SUBTYPE, format)?;
    reader.SetCurrentMediaType(id, None, &wanted)?;
    reader.GetCurrentMediaType(id)
}
fn samples(
    job: &Call,
    r: &IMFSourceReader,
    id: u32,
    mut consume: impl FnMut(Option<IMFMediaType>, i64, Option<IMFSample>) -> Result<bool>,
) -> Result<()> {
    while job.live() {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        unsafe {
            r.ReadSample(
                id,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )
        }
        .map_err(|_| DECODE)?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(DECODE);
        }
        let changed = if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            Some(unsafe { r.GetCurrentMediaType(id) }.map_err(|_| DECODE)?)
        } else {
            None
        };
        if !consume(changed, time, sample)? || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            return Ok(());
        }
    }
    Err(STALE)
}
fn bytes<T>(sample: &IMFSample, use_bytes: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
    struct Lock(IMFMediaBuffer);
    impl Drop for Lock {
        fn drop(&mut self) {
            unsafe {
                let _ = self.0.Unlock();
            }
        }
    }
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer().map_err(|_| DECODE)?;
        let (mut ptr, mut size, mut cap) = (null_mut(), 0, 0);
        buffer
            .Lock(&mut ptr, Some(&mut cap), Some(&mut size))
            .map_err(|_| DECODE)?;
        let _unlock = Lock(buffer);
        if ptr.is_null() || size > cap || size > 256 << 20 {
            return Err(DECODE);
        }
        use_bytes(std::slice::from_raw_parts(ptr, size as usize))
    }
}
fn wave_format(media: &IMFMediaType) -> Result<Vec<u8>> {
    unsafe {
        let (mut wave, mut size) = (null_mut(), 0);
        MFCreateWaveFormatExFromMFMediaType(media, &mut wave, Some(&mut size), 0)
            .map_err(|_| NO_AUDIO)?;
        if wave.is_null() {
            return Err(NO_AUDIO);
        }
        let format = if (16..=65536).contains(&size) {
            let len = if (*wave).wFormatTag == 1 {
                16
            } else {
                size as usize
            };
            Ok(std::slice::from_raw_parts(wave.cast::<u8>(), len).to_vec())
        } else {
            Err(DECODE)
        };
        CoTaskMemFree(Some(wave.cast()));
        format
    }
}
fn audio(job: &Call, reader: &IMFSourceReader, file: &mut File) -> Result<()> {
    let media = unsafe { configure(reader, AUDIO, &MFMediaType_Audio, &MFAudioFormat_PCM) }
        .map_err(|_| NO_AUDIO)?;
    let format = wave_format(&media)?;
    let mut header = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    header.extend((format.len() as u32).to_le_bytes());
    header.extend_from_slice(&format);
    header.extend_from_slice(b"data\0\0\0\0");
    let mut written = 0u32;
    let mut out = BufWriter::new(file);
    out.write_all(&header).map_err(|_| WRITE)?;
    samples(job, reader, AUDIO, |updated, _, sample| {
        if let Some(next) = updated {
            if wave_format(&next)? != format {
                return Err(DECODE);
            }
        }
        if let Some(sample) = sample {
            bytes(&sample, |pcm| {
                written = written
                    .checked_add(pcm.len() as u32)
                    .filter(|n| *n < 0x8000_0000)
                    .ok_or("音频过长，生成的 WAV 将超出 2 GB。")?;
                out.write_all(pcm).map_err(|_| WRITE)
            })?;
        }
        Ok(true)
    })?;
    if written == 0 {
        return Err(NO_AUDIO);
    }
    if written % 2 != 0 {
        out.write_all(&[0]).map_err(|_| WRITE)?
    }
    let end = header.len();
    header[4..8].copy_from_slice(&(written + written % 2 + end as u32 - 8).to_le_bytes());
    header[end - 4..].copy_from_slice(&written.to_le_bytes());
    out.seek(SeekFrom::Start(0))
        .and_then(|_| out.write_all(&header))
        .and_then(|_| out.flush())
        .map_err(|_| WRITE)
}
#[derive(Clone, Copy)]
struct Frame {
    w: usize,
    h: usize,
    stride: i32,
}
impl Frame {
    fn info(media: &IMFMediaType) -> Result<Self> {
        unsafe {
            if media.GetGUID(&MF_MT_SUBTYPE).map_err(|_| DECODE)? != MFVideoFormat_RGB32 {
                return Err(DECODE);
            }
            let size = media.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|_| DECODE)?;
            let (w, h) = ((size >> 32) as usize, size as u32 as usize);
            if w == 0 || h == 0 || w.max(h) > 8192 || w * h > 33554432 {
                return Err(DECODE);
            }
            let stride = media
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or(-(w as i32 * 4), |s| s as i32);
            Ok(Self { w, h, stride })
        }
    }
    fn scale(self, src: &[u8], visible: Self, w: usize, h: usize, pixels: &mut [u8]) -> Result<()> {
        let pitch = self.stride.unsigned_abs() as usize;
        if pitch < self.w * 4 || (self.h - 1) * pitch + self.w * 4 > src.len() {
            return Err(DECODE);
        }
        let (width, height) = (self.w.min(visible.w), self.h.min(visible.h));
        for y in 0..h {
            let row = y * height / h;
            let row = if self.stride < 0 {
                self.h - 1 - row
            } else {
                row
            };
            let scan = &src[row * pitch..][..width * 4];
            for x in 0..w {
                let a = x * width / w;
                let b = (((x + 1) * width / w).max(a + 1) - 1).min(width - 1);
                let at = (y * w + x) * 4;
                for c in 0..3 {
                    pixels[at + c] = ((scan[a * 4 + c] as u16 + scan[b * 4 + c] as u16) / 2) as u8
                }
                pixels[at + 3] = 255;
            }
        }
        Ok(())
    }
}
fn gif(
    job: &Call,
    reader: &IMFSourceReader,
    file: &mut File,
    start: i64,
    seconds: i64,
) -> Result<()> {
    let media = unsafe { configure(reader, VIDEO, &MFMediaType_Video, &MFVideoFormat_RGB32) }
        .map_err(|_| DECODE)?;
    let original = Frame::info(&media)?;
    let mut frame = original;
    let scale = (720. / original.w.max(original.h) as f64).min(1.);
    let target = |v: usize| ((v as f64 * scale).round() as usize).max(1);
    let (w, h) = (target(original.w), target(original.h));
    let mut encoder = Encoder::native(w, h);
    let mut out = BufWriter::new(file.try_clone().map_err(|_| WRITE)?);
    let mut pixels = vec![0; w * h * 4];
    let (begin, end) = (start * SECOND, (start + seconds) * SECOND);
    if begin > 0 {
        unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(begin)) }
            .map_err(|_| TIME)?;
    }
    let (mut next, mut previous) = (begin, -1);
    const STEP: i64 = SECOND / 10;
    samples(job, reader, VIDEO, |updated, t, sample| {
        if let Some(new) = updated {
            frame = Frame::info(&new)?
        }
        let Some(sample) = sample else {
            return Ok(true);
        };
        if t >= end {
            return Ok(false);
        }
        if t >= next {
            if previous >= 0 {
                let delay = ((t - previous + 50000) / 100000).clamp(2, 3000);
                if !encoder.write_frame(&mut out, Some((&pixels, delay as i32))) {
                    return Err(WRITE);
                }
            }
            bytes(&sample, |data| {
                frame.scale(data, original, w, h, &mut pixels)
            })?;
            previous = t;
            next = begin + ((t - begin) / STEP + 1) * STEP;
        }
        Ok(true)
    })?;
    if previous < 0 {
        return Err(TIME);
    }
    let delay = ((end - previous) / 100000).clamp(2, 10) as i32;
    if !encoder.write_frame(&mut out, Some((&pixels, delay)))
        || !encoder.write_frame(&mut out, None)
    {
        return Err(WRITE);
    }
    out.flush().map_err(|_| WRITE)
}
pub(super) fn process(job: &Call, root: &Path, files: &[Input], out: &mut Output) -> Result<()> {
    let [input] = files else {
        return Err("请选择一个视频。");
    };
    let as_gif = text(&job.args, "tool") == "gif";
    let start = job.args["start"].as_i64().unwrap_or(-1);
    let seconds = job.args["seconds"].as_i64().unwrap_or(-1);
    if as_gif && (!(0..=86400).contains(&start) || !(1..=30).contains(&seconds)) {
        return Err(TIME);
    }
    if !matches!(
        input.ext().to_ascii_lowercase().as_str(),
        "mp4" | "m4v" | "mov" | "wmv" | "avi" | "mkv" | "webm"
    ) || !valid(&input.path)
        || !documents::regular(&input.path)
    {
        return Err(INVALID_FILE);
    }
    let mut guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&input.path)
        .map_err(|_| INVALID_FILE)?;
    if !input.sha.is_empty() && input.sha != file_sha(&mut guard, &job.active)? {
        return Err(STALE);
    }
    let _com = super::super::super::super::link::gallery::Apartment::new();
    let _platform = Platform::open()?;
    let reader = unsafe { source(&input.path, as_gif) }.map_err(|_| DECODE)?;
    let (suffix, ext) = if as_gif {
        (" 片段", "gif")
    } else {
        (" 音频", "wav")
    };
    out.write_file(
        root,
        &format!("{}{suffix}", input.stem()),
        ext,
        (1usize << 31) + 65536,
        |file| {
            if as_gif {
                gif(job, &reader, file, start, seconds)?
            } else {
                audio(job, &reader, file)?
            }
            job.check_job()?;
            file_sha(file, &job.active)
        },
    )
}
#[test]
fn offline_pcm_and_video_pipeline() {
    let dir = std::env::temp_dir().join(format!("mori-track-{}", draft::id().unwrap()));
    fs::create_dir(&dir).unwrap();
    let _com = super::super::super::super::link::gallery::Apartment::new();
    let _runtime = Platform::open().unwrap();
    let mut job = Call::new("test".into(), 1, Arc::new(AtomicBool::new(true)), false);
    let mut data = b"RIFF".to_vec();
    data.extend(16036u32.to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    for n in [16u32, 65537, 8000, 16000, 1048578] {
        data.extend(n.to_le_bytes())
    }
    data.extend_from_slice(b"data");
    data.extend(16000u32.to_le_bytes());
    for i in 0..8000 {
        data.extend((i as i16).to_le_bytes())
    }
    let wav = dir.join("in.wav");
    let output = dir.join("out.wav");
    fs::write(&wav, &data).unwrap();
    {
        let reader = unsafe { source(&wav, false) }.unwrap();
        audio(&job, &reader, &mut File::create(&output).unwrap()).unwrap();
        let result = fs::read(&output).unwrap();
        assert_eq!(&result[..4], b"RIFF");
        assert_eq!(&result[result.len() - 16000..], &data[44..]);
    }
    fs::remove_file(wav).unwrap();
    fs::remove_file(output).unwrap();
    if let Some(path) = std::env::var_os("MORI_SHELF_VIDEO_FIXTURE") {
        let mut out = Output::new();
        let input = Input {
            path: path.into(),
            sha: String::new(),
        };
        job.args = json!({"tool":"gif","start":0,"seconds":1});
        process(&job, &dir, &[input], &mut out).unwrap();
        let bytes = fs::read(text(&out.rows[0], "path")).unwrap();
        assert!(bytes.starts_with(b"GIF89a") && bytes.ends_with(&[0x3b]));
        assert!(!text(&out.rows[0], "sha").is_empty());
        eprintln!("GIF fixture {} bytes", bytes.len());
    }
    fs::remove_dir(dir).unwrap();
}
