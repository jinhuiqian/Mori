//! A recording is published only after the encoder has flushed. Aborted
//! sessions own one private staging file and never replace an existing video.
use crate::capture::{gif::Encoder, record::*, Size};
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    core::{Result as WinResult, PCWSTR},
    Win32::{Media::MediaFoundation::*, System::Com::*},
};
const IO: &str = "录制文件写入失败，请检查磁盘空间。";
const CODEC: &str = "无法启动 Windows H.264 编码器。";
struct Platform(bool);
impl Platform {
    unsafe fn start() -> WinResult<Self> {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let mut platform = Self(false);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        platform.0 = true;
        Ok(platform)
    }
}
impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            if self.0 {
                let _ = MFShutdown();
            }
            CoUninitialize();
        }
    }
}
struct Mp4 {
    writer: IMFSinkWriter,
    stream: u32,
    _platform: Platform,
}
impl Mp4 {
    unsafe fn open(path: &Path, plan: Plan) -> WinResult<Self> {
        let platform = Platform::start()?;
        let file = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attr = attributes.as_ref().unwrap();
        attr.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        attr.SetUINT32(&MF_LOW_LATENCY, 1)?;
        let writer = MFCreateSinkWriterFromURL(PCWSTR(file.as_ptr()), None, attr)
            .or_else(|_| MFCreateSinkWriterFromURL(PCWSTR(file.as_ptr()), None, None))?;
        let Size { w, h } = plan.frame;
        let format = |compressed| -> WinResult<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(
                &MF_MT_SUBTYPE,
                if compressed {
                    &MFVideoFormat_H264
                } else {
                    &MFVideoFormat_RGB32
                },
            )?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            t.SetUINT64(&MF_MT_FRAME_RATE, (plan.fps as u64) << 32 | 1)?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1u64 << 32 | 1)?;
            if compressed {
                t.SetUINT32(&MF_MT_AVG_BITRATE, mori_record_bitrate(w, h))?;
                t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
                t.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, plan.fps as u32 * 2)?;
            } else {
                t.SetUINT32(&MF_MT_DEFAULT_STRIDE, w as u32 * 4)?
            }
            Ok(t)
        };
        let stream = writer.AddStream(&format(true)?)?;
        writer.SetInputMediaType(stream, &format(false)?, None)?;
        writer.BeginWriting()?;
        Ok(Self {
            writer,
            stream,
            _platform: platform,
        })
    }
    unsafe fn write(&self, bytes: &[u8], tick: &Tick) -> WinResult<()> {
        let size = bytes.len() as u32;
        let buffer = MFCreateMemoryBuffer(size)?;
        let mut dst = std::ptr::null_mut();
        buffer.Lock(&mut dst, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(size)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(tick.mp4_time)?;
        sample.SetSampleDuration(tick.mp4_duration)?;
        self.writer.WriteSample(self.stream, &sample)
    }
}
enum Sink {
    Gif(Box<Encoder>, BufWriter<File>),
    Mp4(Mp4),
}
struct Stage {
    path: PathBuf,
    committed: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}
pub struct Output {
    sink: Option<Sink>,
    stage: Stage,
    final_path: PathBuf,
    bytes: usize,
    frames: usize,
}
impl Output {
    pub fn open(folder: &Path, plan: Plan, gif: bool) -> Result<Self, &'static str> {
        let Size { w, h } = plan.frame;
        if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
            return Err("请缩小录制区域。");
        }
        let id = crate::todo::draft::id().ok_or(IO)?;
        let ext = if gif { "gif" } else { "mp4" };
        let path = folder.join(format!(".mori-{id}.part.{ext}"));
        let final_path = folder.join(format!(
            "Mori-{}-{}.{}",
            super::planner::now(),
            &id[..8],
            ext
        ));
        let file = File::create_new(&path).map_err(|_| IO)?;
        let stage = Stage {
            path,
            committed: false,
        };
        let sink = if gif {
            Sink::Gif(
                Box::new(Encoder::native(w as usize, h as usize)),
                BufWriter::new(file),
            )
        } else {
            drop(file);
            Sink::Mp4(unsafe { Mp4::open(&stage.path, plan) }.map_err(|_| CODEC)?)
        };
        Ok(Self {
            sink: Some(sink),
            stage,
            final_path,
            bytes: (w * h * 4) as usize,
            frames: 0,
        })
    }
    pub fn push(&mut self, bgra: &[u8], tick: &Tick) -> Result<(), &'static str> {
        if bgra.len() != self.bytes {
            return Err(IO);
        }
        match self.sink.as_mut().ok_or(IO)? {
            Sink::Mp4(m) => unsafe { m.write(bgra, tick) }.map_err(|_| IO)?,
            Sink::Gif(e, file) => {
                if !e.write_frame(file, Some((bgra, tick.gif_delay))) {
                    return Err(IO);
                }
            }
        }
        self.frames += 1;
        Ok(())
    }
    pub fn finish(mut self) -> Result<PathBuf, &'static str> {
        if self.frames == 0 {
            return Err("还没有录到画面。");
        }
        match self.sink.take().ok_or(IO)? {
            Sink::Mp4(m) => unsafe { m.writer.Finalize() }.map_err(|_| IO)?,
            Sink::Gif(mut e, mut file) => {
                if !e.write_frame(&mut file, None) {
                    return Err(IO);
                }
                file.flush().map_err(|_| IO)?;
                file.get_ref().sync_all().map_err(|_| IO)?;
            }
        }
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if fs::metadata(&self.stage.path).map_err(|_| IO)?.len() < 32
            || unsafe {
                windows_sys::Win32::Storage::FileSystem::MoveFileExW(
                    wide(&self.stage.path).as_ptr(),
                    wide(&self.final_path).as_ptr(),
                    8,
                )
            } == 0
        {
            return Err(IO);
        }
        self.stage.committed = true;
        Ok(self.final_path)
    }
}
#[test]
fn synthetic_encoders_publish_only_finalized_files() {
    let dir =
        std::env::temp_dir().join(format!("mori-codecs-{}", crate::todo::draft::id().unwrap()));
    fs::create_dir(&dir).unwrap();
    for gif in [true, false] {
        let plan = mori_record_plan(Size { w: 320, h: 180 }, gif);
        let mut output = Output::open(&dir, plan, gif).unwrap();
        let mut frame = vec![255u8; 320 * 180 * 4];
        for i in 0..12 {
            for y in 46..128 {
                for x in 0..320 {
                    let at = (y * 320 + x) * 4;
                    frame[at..at + 3].copy_from_slice(if (i * 19..i * 19 + 74).contains(&x) {
                        &[222, 104, 43]
                    } else {
                        &[234, 236, 239]
                    })
                }
            }
            output
                .push(
                    &frame,
                    &mori_record_tick(
                        (i as i64) * plan.interval_us as i64,
                        plan.interval_us as i64,
                        plan.interval_us,
                    ),
                )
                .unwrap();
        }
        let path = output.finish().unwrap();
        let bytes = fs::read(&path).unwrap();
        if gif {
            assert!(bytes.starts_with(b"GIF89a") && bytes.ends_with(&[0x3b]))
        } else {
            for tag in [b"ftyp", b"avc1", b"moov", b"mdat"] {
                assert!(bytes.windows(4).any(|v| v == tag))
            }
        }
        if let Some(out) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            fs::copy(
                &path,
                PathBuf::from(out).join(if gif {
                    "mori-motion.gif"
                } else {
                    "mori-motion.mp4"
                }),
            )
            .unwrap();
        }
        fs::remove_file(path).unwrap()
    }
    drop(Output::open(&dir, mori_record_plan(Size { w: 64, h: 64 }, true), true).unwrap());
    fs::remove_dir(dir).unwrap()
}
