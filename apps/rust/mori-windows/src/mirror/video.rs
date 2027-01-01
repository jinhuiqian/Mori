//! H.264 -> NV12 -> the child window swap chain. All COM objects belong
//! to the presentation thread. No desktop capture or readback is involved.
use std::{mem::ManuallyDrop as Md, ptr::null_mut};
use windows::{
    core::{Error, Interface, Result},
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, HMODULE, HWND, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        Media::MediaFoundation::*,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    },
};

pub(super) struct Media;
impl Media {
    pub fn init() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL)? }
        Ok(Self)
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
        }
    }
}
fn missing() -> Error {
    Error::from_hresult(E_FAIL)
}
fn valid(w: u32, h: u32) -> bool {
    (48..=4096).contains(&w) && (48..=4096).contains(&h) && w * h <= 9_437_184
}
struct Locked<'a>(&'a IMFMediaBuffer, *mut u8, u32);
impl<'a> Locked<'a> {
    unsafe fn lock(buffer: &'a IMFMediaBuffer) -> Result<Self> {
        let (mut ptr, mut bytes) = (null_mut(), 0);
        buffer.Lock(&mut ptr, None, Some(&mut bytes))?;
        Ok(Self(buffer, ptr, bytes))
    }
}
impl Drop for Locked<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Unlock();
        }
    }
}

// MirrorService requests SDR, BT.709 and video (16..235) levels. Respect
// explicit codec metadata, including when the decoder changes output types.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct VideoColor {
    full: bool,
    sd_matrix: bool,
}
impl VideoColor {
    fn from_stream(matrix: Option<u32>, nominal: Option<u32>) -> Self {
        Self {
            full: nominal == Some(MFNominalRange_0_255.0 as u32),
            sd_matrix: matrix == Some(MFVideoTransferMatrix_BT601.0 as u32),
        }
    }
    fn space(self) -> DXGI_COLOR_SPACE_TYPE {
        match (self.sd_matrix, self.full) {
            (true, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601,
            (true, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
            (false, true) => DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
            (false, false) => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
        }
    }
    unsafe fn configure(self, render: &ID3D11VideoContext, processor: &ID3D11VideoProcessor) {
        // Suppress driver playback effects on screen content. The DXGI
        // surface is a normal full-range, SDR BGRA desktop surface.
        render.VideoProcessorSetStreamAutoProcessingMode(processor, 0, false);
        if let Ok(ctx) = render.cast::<ID3D11VideoContext1>() {
            ctx.VideoProcessorSetStreamColorSpace1(processor, 0, self.space());
            ctx.VideoProcessorSetOutputColorSpace1(
                processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
        } else {
            // D3D11_VIDEO_PROCESSOR_COLOR_SPACE packs the matrix at bit 2,
            // and the two-bit video nominal range at bits 4..5. Its enum
            // numbering differs from Media Foundation's MFNominalRange.
            let nominal = if self.full {
                D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255
            } else {
                D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_16_235
            };
            let input = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (u32::from(!self.sd_matrix) << 2) | ((nominal.0 as u32) << 4),
            };
            let output = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255.0 as u32) << 4,
            };
            render.VideoProcessorSetStreamColorSpace(processor, 0, &input);
            render.VideoProcessorSetOutputColorSpace(processor, &output);
        }
    }
}
pub(super) struct Decoder {
    color: VideoColor,
    transform: IMFTransform,
    pub config: Vec<u8>,
    pub dims: (u32, u32),
    pub rate: u32,
    waiting: bool,
}
impl Decoder {
    pub fn new(w: u32, h: u32, rate: u32, manager: Option<&IMFDXGIDeviceManager>) -> Result<Self> {
        if !valid(w, h) || !(1..=120).contains(&rate) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        unsafe {
            let t: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(a) = t.GetAttributes() {
                let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            if let Some(m) = manager {
                t.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize)?
            }
            let ty = MFCreateMediaType()?;
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            ty.SetUINT64(&MF_MT_FRAME_SIZE, (w as u64) << 32 | h as u64)?;
            ty.SetUINT64(&MF_MT_FRAME_RATE, (rate as u64) << 32 | 1)?;
            ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
            ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetInputType(0, &ty, 0)?;
            let mut d = Self {
                color: VideoColor::default(),
                transform: t,
                config: vec![],
                dims: (w, h),
                rate,
                waiting: true,
            };
            d.output()?;
            d.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(d)
        }
    }
    unsafe fn output(&mut self) -> Result<()> {
        for i in 0..64 {
            let ty = self.transform.GetOutputAvailableType(0, i)?;
            if ty.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                continue;
            }
            let n = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((n >> 32) as u32, n as u32);
            if !valid(w, h) {
                return Err(Error::from_hresult(E_INVALIDARG));
            }
            self.transform.SetOutputType(0, &ty, 0)?;
            self.dims = (w, h);
            self.color = VideoColor::from_stream(
                ty.GetUINT32(&MF_MT_YUV_MATRIX).ok(),
                ty.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok(),
            );
            return Ok(());
        }
        Err(missing())
    }
    // The caller receives the latest complete sample only. Intervening
    // prediction frames still go through the transform in decode order.
    unsafe fn drain(&mut self, last: &mut Option<IMFSample>) -> Result<()> {
        for _ in 0..20 {
            let info = self.transform.GetOutputStreamInfo(0)?;
            let mut slot = MFT_OUTPUT_DATA_BUFFER::default();
            if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                let length = info.cbSize.max(self.dims.0 * self.dims.1 * 3 / 2);
                if length > 64 << 20 {
                    return Err(missing());
                }
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(length)?)?;
                slot.pSample = Md::new(Some(sample));
            }
            let mut status = 0;
            let result =
                self.transform
                    .ProcessOutput(0, std::slice::from_mut(&mut slot), &mut status);
            let sample = Md::take(&mut slot.pSample);
            drop(Md::take(&mut slot.pEvents));
            match result {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.output()?;
                    *last = None;
                }
                Err(e) => return Err(e),
                Ok(()) => {
                    if sample.is_some() {
                        *last = sample
                    }
                }
            }
        }
        Ok(())
    }
    pub fn feed(&mut self, key: bool, pts: i64, data: &[u8]) -> Result<Option<IMFSample>> {
        if data.is_empty()
            || data.len() > 8 << 20
            || self.config.len() > 65536
            || !(0..=10_000_000_000_000_000).contains(&pts)
        {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        if self.waiting && !key {
            return Ok(None);
        }
        self.waiting = false;
        let prefix = if key { self.config.as_slice() } else { &[] };
        let length = (prefix.len() + data.len()) as u32;
        unsafe {
            let buf = MFCreateMemoryBuffer(length)?;
            {
                let raw = Locked::lock(&buf)?;
                let dst = std::slice::from_raw_parts_mut(raw.1, length as usize);
                dst[..prefix.len()].copy_from_slice(prefix);
                dst[prefix.len()..].copy_from_slice(data);
            }
            buf.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buf)?;
            sample.SetSampleTime(pts * 10)?;
            sample.SetSampleDuration(10_000_000 / self.rate as i64)?;
            if key {
                sample.SetUINT32(&MFSampleExtension_CleanPoint, 1)?
            }
            let mut last = None;
            match self.transform.ProcessInput(0, &sample, 0) {
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    self.drain(&mut last)?;
                    self.transform.ProcessInput(0, &sample, 0)?;
                }
                v => v?,
            }
            self.drain(&mut last)?;
            Ok(last)
        }
    }
}

struct Blitter {
    color: VideoColor,
    size: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    outputs: Vec<ID3D11VideoProcessorOutputView>,
}
pub(super) struct Surface {
    blit: Option<Blitter>,
    upload: Option<ID3D11Texture2D>,
    swap: IDXGISwapChain1,
    extent: (u32, u32),
    manager: IMFDXGIDeviceManager,
    video: ID3D11VideoDevice,
    render: ID3D11VideoContext,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}
impl Surface {
    pub unsafe fn new(widget: windows_sys::Win32::Foundation::HWND) -> Result<Self> {
        let (mut device, mut ctx) = (None, None);
        let create = |driver, d: &mut _, c: &mut _| {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(d),
                None,
                Some(c),
            )
        };
        create(D3D_DRIVER_TYPE_HARDWARE, &mut device, &mut ctx)
            .or_else(|_| create(D3D_DRIVER_TYPE_WARP, &mut device, &mut ctx))?;
        let device = device.ok_or_else(missing)?;
        let context = ctx.ok_or_else(missing)?;
        if let Ok(m) = context.cast::<ID3D11Multithread>() {
            let _ = m.SetMultithreadProtected(true);
        }
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(missing)?;
        manager.ResetDevice(&device, token)?;
        let factory: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 1,
            Height: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let swap = factory.CreateSwapChainForHwnd(&device, HWND(widget), &desc, None, None)?;
        factory.MakeWindowAssociation(HWND(widget), DXGI_MWA_NO_ALT_ENTER)?;
        if let Ok(dxgi) = device.cast::<IDXGIDevice1>() {
            let _ = dxgi.SetMaximumFrameLatency(1);
        }
        Ok(Self {
            video: device.cast()?,
            render: context.cast()?,
            manager,
            device,
            context,
            extent: (1, 1),
            swap,
            upload: None,
            blit: None,
        })
    }
    pub fn configure(&mut self, w: u32, h: u32, rate: u32) -> Result<Decoder> {
        self.upload = None;
        self.blit = None;
        Decoder::new(w, h, rate, Some(&self.manager)).or_else(|_| Decoder::new(w, h, rate, None))
    }
    unsafe fn source(
        &mut self,
        frame: &IMFSample,
        dims: (u32, u32),
    ) -> Result<(ID3D11Texture2D, u32)> {
        let buffer = frame.GetBufferByIndex(0)?;
        if let Ok(dxgi) = buffer.cast::<IMFDXGIBuffer>() {
            let mut obj = null_mut();
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut obj)?;
            let tex = ID3D11Texture2D::from_raw(obj);
            return Ok((tex, dxgi.GetSubresourceIndex()?));
        }
        let (w, h) = dims;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        if let Some(tex) = &self.upload {
            tex.GetDesc(&mut desc)
        }
        if (desc.Width, desc.Height) != dims {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_DECODER.0 as u32,
                ..Default::default()
            };
            self.device
                .CreateTexture2D(&desc, None, Some(&mut self.upload))?;
        }
        let texture = self.upload.as_ref().ok_or_else(missing)?;
        let src = Locked::lock(&buffer)?;
        if src.2 < w * h * 3 / 2 {
            return Err(missing());
        }
        self.context
            .UpdateSubresource(texture, 0, None, src.1.cast(), w, w * h);
        Ok((texture.clone(), 0))
    }
    pub unsafe fn present(
        &mut self,
        sample: &IMFSample,
        decoder: &Decoder,
        visible: (u32, u32),
        destination: (u32, u32),
    ) -> Result<()> {
        self.convert(sample, decoder, visible, destination)?;
        self.swap.Present(1, DXGI_PRESENT(0)).ok()
    }
    unsafe fn convert(
        &mut self,
        sample: &IMFSample,
        decoder: &Decoder,
        visible: (u32, u32),
        destination: (u32, u32),
    ) -> Result<()> {
        if self.extent != destination {
            self.blit = None;
            self.context.ClearState();
            self.swap.ResizeBuffers(
                2,
                destination.0,
                destination.1,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
            self.extent = destination;
        }
        let (tex, sub) = self.source(sample, decoder.dims)?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        tex.GetDesc(&mut desc);
        let input = (desc.Width, desc.Height);
        if self
            .blit
            .as_ref()
            .is_none_or(|b| b.size != input || b.color != decoder.color)
        {
            let rate = DXGI_RATIONAL {
                Numerator: decoder.rate,
                Denominator: 1,
            };
            let info = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputWidth: input.0,
                InputHeight: input.1,
                OutputWidth: destination.0,
                OutputHeight: destination.1,
                InputFrameRate: rate,
                OutputFrameRate: rate,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let enumerator = self.video.CreateVideoProcessorEnumerator(&info)?;
            let processor = self.video.CreateVideoProcessor(&enumerator, 0)?;
            let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut out = None;
            self.video
                .CreateVideoProcessorOutputView(&back, &enumerator, &desc, Some(&mut out))?;
            decoder.color.configure(&self.render, &processor);
            self.blit = Some(Blitter {
                color: decoder.color,
                size: input,
                enumerator,
                processor,
                outputs: vec![out.ok_or_else(missing)?],
            })
        }
        let b = self.blit.as_ref().unwrap();
        let mut v = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        v.Anonymous.Texture2D.ArraySlice = sub;
        let mut source = None;
        self.video
            .CreateVideoProcessorInputView(&tex, &b.enumerator, &v, Some(&mut source))?;
        let rect = |w: u32, h: u32| RECT {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        let src = rect(input.0.min(visible.0), input.1.min(visible.1));
        let dst = rect(destination.0, destination.1);
        self.render
            .VideoProcessorSetStreamSourceRect(&b.processor, 0, true, Some(&src));
        self.render
            .VideoProcessorSetStreamDestRect(&b.processor, 0, true, Some(&dst));
        self.render
            .VideoProcessorSetOutputTargetRect(&b.processor, true, Some(&dst));
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: Md::new(source),
            ..Default::default()
        };
        let result = self.render.VideoProcessorBlt(
            &b.processor,
            &b.outputs[0],
            0,
            std::slice::from_ref(&stream),
        );
        Md::drop(&mut stream.pInputSurface);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    #[test]
    fn screen_levels_follow_metadata() {
        assert_eq!(
            VideoColor::from_stream(None, None).space(),
            DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
        );
        assert_eq!(
            VideoColor::from_stream(
                Some(MFVideoTransferMatrix_BT601.0 as u32),
                Some(MFNominalRange_0_255.0 as u32)
            )
            .space(),
            DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P601
        );
        assert_eq!(
            VideoColor::from_stream(
                Some(MFVideoTransferMatrix_BT709.0 as u32),
                Some(MFNominalRange_16_235.0 as u32)
            )
            .space(),
            DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
        );
    }
    // Opt-in because CI can run without a D3D video device. Only a private,
    // never-presented swap chain is read. No desktop or phone is captured.
    #[test]
    #[ignore = "requires a D3D11 video processor"]
    fn synthetic_nv12_levels_on_hidden_surface() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            let widget = CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                128,
                64,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!widget.is_null());
            {
                let _media = Media::init().unwrap();
                let mut surface = Surface::new(widget).unwrap();
                let mut decoder = surface.configure(128, 64, 30).unwrap();
                for full in [false, true] {
                    decoder.color = VideoColor {
                        full,
                        sd_matrix: false,
                    };
                    let sample = MFCreateSample().unwrap();
                    let n = 128 * 64;
                    let buf = MFCreateMemoryBuffer((n * 3 / 2) as u32).unwrap();
                    {
                        let lock = Locked::lock(&buf).unwrap();
                        let pixels = std::slice::from_raw_parts_mut(lock.1, n * 3 / 2);
                        let y = if full {
                            [0, 255, 128, 54]
                        } else {
                            [16, 235, 126, 63]
                        };
                        for row in pixels[..n].chunks_exact_mut(128) {
                            for (band, level) in row.chunks_exact_mut(32).zip(y) {
                                band.fill(level);
                            }
                        }
                        for row in pixels[n..].chunks_exact_mut(128) {
                            row.fill(128);
                            for pair in row[96..].chunks_exact_mut(2) {
                                pair.copy_from_slice(if full { &[99, 255] } else { &[102, 240] });
                            }
                        }
                    }
                    buf.SetCurrentLength((n * 3 / 2) as u32).unwrap();
                    sample.AddBuffer(&buf).unwrap();
                    surface
                        .convert(&sample, &decoder, (128, 64), (128, 64))
                        .unwrap();
                    let back: ID3D11Texture2D = surface.swap.GetBuffer(0).unwrap();
                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                    back.GetDesc(&mut desc);
                    desc.Usage = D3D11_USAGE_STAGING;
                    desc.BindFlags = 0;
                    desc.MiscFlags = 0;
                    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                    let mut staging = None;
                    surface
                        .device
                        .CreateTexture2D(&desc, None, Some(&mut staging))
                        .unwrap();
                    let staging = staging.unwrap();
                    surface.context.CopyResource(&staging, &back);
                    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                    surface
                        .context
                        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                        .unwrap();
                    let line = std::slice::from_raw_parts(
                        map.pData.cast::<u8>().add(map.RowPitch as usize * 32),
                        128 * 4,
                    );
                    let colors =
                        [16, 48, 80, 112].map(|x| [line[x * 4 + 2], line[x * 4 + 1], line[x * 4]]);
                    surface.context.Unmap(&staging, 0);
                    println!("NV12 full={full} RGB {colors:?}");
                    for (actual, expected) in colors.into_iter().zip([
                        [0, 0, 0],
                        [255, 255, 255],
                        [128, 128, 128],
                        [255, 0, 0],
                    ]) {
                        assert!(actual
                            .into_iter()
                            .zip(expected)
                            .all(|(v, e)| v.abs_diff(e) <= 4));
                    }
                }
            }
            DestroyWindow(widget);
            CoUninitialize()
        }
    }
    #[test]
    fn decode_existing_grid_through_windows_h264() {
        // Existing 160 x 96 baseline fixture, no screen or camera capture.
        let mp4 = include_bytes!("../../../../../tests/fixtures/mirror-grid.mp4");
        let word = |at: usize| u32::from_be_bytes(mp4[at..at + 4].try_into().unwrap()) as usize;
        let find = |s: &[u8]| mp4.windows(4).position(|v| v == s).unwrap();
        let _com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
        {
            let _media = Media::init().unwrap();
            let mut d = Decoder::new(160, 96, 8, None).unwrap();
            let mut p = find(b"avcC") + 10;
            for i in 0..2 {
                if i != 0 {
                    p += 1
                }
                let n = u16::from_be_bytes(mp4[p..p + 2].try_into().unwrap()) as usize;
                p += 2;
                d.config.extend([0, 0, 0, 1]);
                d.config.extend_from_slice(&mp4[p..p + n]);
                p += n;
            }
            let mut p = find(b"mdat") + 12;
            let mut out = None;
            for i in 0..8 {
                let n = word(p);
                p += 4;
                let mut data = vec![0, 0, 0, 1];
                data.extend_from_slice(&mp4[p..p + n]);
                p += n;
                out = d.feed(i == 0, i * 125000, &data).unwrap().or(out);
            }
            unsafe {
                d.transform
                    .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                    .unwrap();
                d.drain(&mut out).unwrap();
            }
            let sample = out.expect("a decoded NV12 frame");
            unsafe {
                let buf = sample.ConvertToContiguousBuffer().unwrap();
                let raw = Locked::lock(&buf).unwrap();
                assert!(raw.2 >= 160 * 96 * 3 / 2);
                let luma = std::slice::from_raw_parts(raw.1, 160 * 96);
                assert!(luma.iter().max().unwrap() - luma.iter().min().unwrap() > 24);
            }
        }
        unsafe { CoUninitialize() }
    }
}
