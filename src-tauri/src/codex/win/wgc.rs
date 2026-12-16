//! 只捕获调用方已验证的 HWND。client 和 area 均为屏幕物理像素坐标。
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows::{
    core::{factory, Interface},
    Foundation::{IClosable, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, RPC_E_CHANGED_MODE},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice, DXGI_ERROR_WAS_STILL_DRAWING,
            },
        },
        System::{
            Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
                RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
            },
        },
    },
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS},
    UI::WindowsAndMessaging::GetWindowRect,
};

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { RoUninitialize() }
        }
    }
}

// 初始化中途失败也关闭已创建的会话、帧池和帧。
struct Close<T: Interface>(T);
impl<T: Interface> Drop for Close<T> {
    fn drop(&mut self) {
        if let Ok(c) = self.0.cast::<IClosable>() {
            let _ = c.Close();
        }
    }
}

fn contains(outer: RECT, inner: RECT) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && inner.right <= outer.right
        && inner.bottom <= outer.bottom
        && inner.left < inner.right
        && inner.top < inner.bottom
}

fn matches_size(r: RECT, size: SizeInt32) -> bool {
    r.right.checked_sub(r.left) == Some(size.Width)
        && r.bottom.checked_sub(r.top) == Some(size.Height)
}

unsafe fn bounds(hwnd: HWND, client: RECT, size: SizeInt32) -> Result<RECT, &'static str> {
    let mut r = RECT::default();
    // WGC 通常排除不可见的调整大小边框。只接受尺寸精确一致的来源。
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        (&mut r as *mut RECT).cast(),
        size_of::<RECT>() as u32,
    ) >= 0
        && matches_size(r, size)
        && contains(r, client)
    {
        return Ok(r);
    }
    if GetWindowRect(hwnd, &mut r) != 0 && matches_size(r, size) && contains(r, client) {
        return Ok(r);
    }
    if matches_size(client, size) && contains(client, client) {
        return Ok(client);
    }
    Err("WGC 窗口边界不匹配")
}

fn crop(origin: RECT, client: RECT, area: RECT) -> Result<D3D11_BOX, &'static str> {
    if !contains(origin, client) || !contains(client, area) {
        return Err("WGC 裁剪越界");
    }
    Ok(D3D11_BOX {
        left: area.left.abs_diff(origin.left),
        top: area.top.abs_diff(origin.top),
        right: area.right.abs_diff(origin.left),
        bottom: area.bottom.abs_diff(origin.top),
        front: 0,
        back: 1,
    })
}

// SystemRelativeTime 是 QPC 时间，单位 100ns。先采样 Instant，使舍入和调度延迟只会保守地低估采集时刻。
fn timestamp(now: Instant, counter: i64, frequency: i64, ticks: i64) -> Option<Instant> {
    if frequency <= 0 || counter <= 0 || ticks <= 0 {
        return None;
    }
    let current = (counter as i128 * 10_000_000 + frequency as i128 - 1) / frequency as i128;
    // DWM 可提前交付下一次呈现的帧（本机实测约 8–11ms）。不把未来时间交给调用方。
    let delta = current - ticks as i128;
    if delta < -333_334 {
        return None;
    }
    let age = u64::try_from(delta.max(0)).ok()?;
    now.checked_sub(Duration::from_nanos(age.checked_mul(100)?))
}

struct Staging {
    texture: ID3D11Texture2D,
    size: (u32, u32),
    pending: Option<(RECT, Instant)>,
}

// A single coalesced hint. The callback never accesses the frame or D3D context.
struct Arrival {
    token: i64,
    rx: Receiver<()>,
}
impl Arrival {
    fn subscribe(pool: &Direct3D11CaptureFramePool) -> Option<Self> {
        let (tx, rx) = sync_channel(1);
        let handler = TypedEventHandler::new(move |_, _| {
            let _ = tx.try_send(());
            Ok(())
        });
        let token = pool.FrameArrived(&handler).ok()?;
        Some(Self { token, rx })
    }
}
struct Mapping<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        unsafe { self.0.Unmap(self.1, 0) }
    }
}

pub(super) struct Engine {
    // HWND 是原始指针，保持 !Send 和 !Sync。WinRT 必须在所有接口释放后在原线程反初始化。
    hwnd: HWND,
    client: RECT,
    origin: RECT,
    size: SizeInt32,
    frequency: i64,
    last_ticks: i64,
    request: Option<Instant>,
    arrival: Option<Arrival>,
    pub(super) received: Option<Instant>,
    pub(super) trace: Option<crate::diagnostics::WgcTrace>,
    _session: Close<GraphicsCaptureSession>,
    pool: Close<Direct3D11CaptureFramePool>,
    _item: GraphicsCaptureItem,
    _direct: Close<IDirect3DDevice>,
    staging: Option<Staging>,
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    _apartment: Apartment,
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(a) = self.arrival.take() {
            let _ = self.pool.0.RemoveFrameArrived(a.token);
        }
    }
}
impl Engine {
    pub(super) fn wait(&self, remaining: Duration) -> bool {
        use crate::timing::capture::{WGC_EVENT_WAIT, WGC_POLL};
        if self.received.is_none() {
            if let Some(a) = &self.arrival {
                match a.rx.recv_timeout(remaining.min(WGC_EVENT_WAIT)) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => return true,
                    Err(RecvTimeoutError::Disconnected) => (),
                }
            }
        }
        std::thread::sleep(remaining.min(WGC_POLL));
        false
    }

    pub(super) unsafe fn new(hwnd: HWND, client: RECT) -> Result<Self, &'static str> {
        let apartment = match RoInitialize(RO_INIT_MULTITHREADED) {
            Ok(()) => Apartment(true),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Apartment(false),
            _ => return Err("WGC 初始化 WinRT 失败"),
        };
        let mut frequency = 0;
        QueryPerformanceFrequency(&mut frequency).map_err(|_| "WGC 读取时钟频率失败")?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|_| "WGC 窗口捕获接口不可用")?;
        let item: GraphicsCaptureItem = interop
            .CreateForWindow(windows::Win32::Foundation::HWND(hwnd))
            .map_err(|_| "WGC 创建窗口捕获项失败")?;
        let size = item.Size().map_err(|_| "WGC 获取窗口尺寸失败")?;
        let origin = bounds(hwnd, client, size)?;
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|_| "WGC 创建 D3D11 设备失败")?;
        let device = device.ok_or("WGC 缺少 D3D11 设备")?;
        let context = context.ok_or("WGC 缺少 D3D11 上下文")?;
        let dxgi: IDXGIDevice = device.cast().map_err(|_| "WGC 获取 DXGI 设备失败")?;
        let direct = Close(
            CreateDirect3D11DeviceFromDXGIDevice(&dxgi)
                .and_then(|d| d.cast::<IDirect3DDevice>())
                .map_err(|_| "WGC 转换 WinRT 设备失败")?,
        );
        let pool = Close(
            Direct3D11CaptureFramePool::CreateFreeThreaded(
                &direct.0,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )
            .map_err(|_| "WGC 创建帧池失败")?,
        );
        let session = Close(
            pool.0
                .CreateCaptureSession(&item)
                .map_err(|_| "WGC 创建会话失败")?,
        );
        session
            .0
            .SetIsCursorCaptureEnabled(false)
            .map_err(|_| "WGC 禁用光标失败")?;
        // Apply before starting every session, including short-lived screenshots.
        // Older Windows versions may lack this property. Windows policy or another
        // capturer may still require a border. Neither is a capture failure.
        let _ = session.0.SetIsBorderRequired(false);
        session.0.StartCapture().map_err(|_| "WGC 启动捕获失败")?;
        Ok(Self {
            hwnd,
            client,
            origin,
            size,
            frequency,
            last_ticks: 0,
            request: None,
            received: None,
            arrival: Arrival::subscribe(&pool.0),
            trace: None,
            _session: session,
            pool,
            _item: item,
            _direct: direct,
            staging: None,
            context,
            device,
            _apartment: apartment,
        })
    }

    fn latest(&mut self) -> Result<Option<Close<Direct3D11CaptureFrame>>, &'static str> {
        let mut latest = None;
        // 最多取帧池容量，避免生产端不断补帧导致轮询无法返回。
        for _ in 0..2 {
            let frame = match self.pool.0.TryGetNextFrame() {
                Ok(f) => Close(f),
                // 成功但返回空指针时，windows-core 的 from_abi 返回 Error::empty()。
                Err(e) if e.code().is_ok() => break,
                Err(_) => return Err("WGC 取帧失败"),
            };
            let ticks = frame
                .0
                .SystemRelativeTime()
                .map_err(|_| "WGC 获取帧时间失败")?
                .Duration;
            if ticks > self.last_ticks {
                self.last_ticks = ticks;
                latest = Some(frame);
            }
        }
        Ok(latest)
    }

    pub(super) unsafe fn frame(
        &mut self,
        area: RECT,
        not_before: Instant,
        bytes: &mut Vec<u8>,
        direct: &mut Option<&mut dyn FnMut(&[u8])>,
    ) -> Result<Option<Instant>, &'static str> {
        let region = crop(self.origin, self.client, area)?;
        // 预测呈现时间可能晚于下一次请求的起点。复用会话时主动丢弃上一轮积压的帧和回读。
        if self
            .request
            .replace(not_before)
            .is_some_and(|old| old != not_before)
        {
            if let Some(stage) = self.staging.as_mut() {
                stage.pending = None;
            }
            if let Some(a) = &self.arrival {
                let _ = a.rx.try_recv();
            }
            let queued = self.latest()?;
            if let Some(t) = &mut self.trace {
                t.drained += u32::from(queued.is_some());
            }
            drop(queued);
            // A post-drain arrival can be consumed immediately without a forced sleep.
        }
        // 优先完成同一次调用的 GPU 回读，否则高帧率下每次轮询都可能覆盖未完成的拷贝。
        let pending = self.staging.as_mut().is_some_and(|stage| {
            stage.pending = stage.pending.filter(|(requested, at)| {
                *at >= not_before && contains(*requested, area) && contains(area, *requested)
            });
            stage.pending.is_some()
        });
        if !pending {
            let Some(frame) = self.latest()? else {
                if let Some(t) = &mut self.trace {
                    t.empty_polls += 1;
                }
                return Ok(None);
            };
            let mut counter = 0;
            let now = Instant::now();
            QueryPerformanceCounter(&mut counter).map_err(|_| "WGC 读取时钟失败")?;
            let Some(at) = timestamp(now, counter, self.frequency, self.last_ticks)
                .filter(|t| *t >= not_before)
            else {
                if let Some(t) = &mut self.trace {
                    t.rejected_time += 1;
                }
                return Ok(None);
            };
            self.received = Some(Instant::now());
            if let Some(t) = &mut self.trace {
                t.fresh_at_us = Some(not_before.elapsed().as_micros() as u64);
            }
            if frame.0.ContentSize().map_err(|_| "WGC 读取帧尺寸失败")? != self.size {
                return Err("WGC 帧尺寸已变化");
            }
            self.copy(&frame.0, region, area, at)?;
            if let Some(t) = &mut self.trace {
                t.submitted_at_us = Some(not_before.elapsed().as_micros() as u64);
            }
        }
        let Some(stage) = self.staging.as_mut() else {
            return Ok(None);
        };
        let Some((_, at)) = stage.pending.take() else {
            return Ok(None);
        };
        let current = bounds(self.hwnd, self.client, self.size)?;
        if current.left != self.origin.left || current.top != self.origin.top {
            return Err("WGC 窗口位置已变化");
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        match self.context.Map(
            &stage.texture,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
            Some(&mut mapped),
        ) {
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => {
                if let Some(t) = &mut self.trace {
                    t.gpu_busy += 1;
                }
                stage.pending = Some((area, at));
                return Ok(None);
            }
            Err(_) => return Err("WGC 映射回读纹理失败"),
            Ok(()) => (),
        }
        if let Some(t) = &mut self.trace {
            t.mapped_at_us = Some(not_before.elapsed().as_micros() as u64);
        }
        let _mapping = Mapping(&self.context, &stage.texture);
        let (width, height) = stage.size;
        let row = width as usize * 4;
        let pitch = mapped.RowPitch as usize;
        read_rows(&mapped, row, pitch, height as usize, bytes, direct)?;
        Ok(Some(at))
    }

    unsafe fn copy(
        &mut self,
        frame: &Direct3D11CaptureFrame,
        region: D3D11_BOX,
        area: RECT,
        at: Instant,
    ) -> Result<(), &'static str> {
        let surface = frame.Surface().map_err(|_| "WGC 读取帧表面失败")?;
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().map_err(|_| "WGC 获取 DXGI 接口失败")?;
        let texture: ID3D11Texture2D = access.GetInterface().map_err(|_| "WGC 获取源纹理失败")?;
        let mut source = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut source);
        if source.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || source.SampleDesc.Count != 1
            || source.Width < region.right
            || source.Height < region.bottom
        {
            return Err("WGC 源纹理格式或尺寸异常");
        }
        let size = (region.right - region.left, region.bottom - region.top);
        if self.staging.as_ref().map(|s| s.size) != Some(size) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: source.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..Default::default()
            };
            let mut dst = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut dst))
                .map_err(|_| "WGC 创建回读纹理失败")?;
            self.staging = Some(Staging {
                texture: dst.ok_or("WGC 缺少回读纹理")?,
                size,
                pending: None,
            });
        }
        let stage = self.staging.as_mut().ok_or("WGC 回读纹理不可用")?;
        self.context
            .CopySubresourceRegion(&stage.texture, 0, 0, 0, 0, &texture, 0, Some(&region));
        self.context.Flush();
        stage.pending = Some((area, at));
        Ok(())
    }
}

// Safety: the mapping must stay alive for all rows until the callback returns.
unsafe fn read_rows(
    mapped: &D3D11_MAPPED_SUBRESOURCE,
    row: usize,
    pitch: usize,
    height: usize,
    bytes: &mut Vec<u8>,
    direct: &mut Option<&mut dyn FnMut(&[u8])>,
) -> Result<(), &'static str> {
    if mapped.pData.is_null() || pitch < row {
        Err("WGC 回读行跨度异常")
    } else {
        bytes.clear();
        // Only borrow packed textures. Never expose padding or let the slice escape Unmap.
        if pitch == row {
            let raw = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), row * height);
            if let Some(render) = direct.take() {
                render(raw);
            } else {
                bytes.extend_from_slice(raw);
            }
            return Ok(());
        }
        bytes.reserve(row * height);
        for y in 0..height {
            bytes.extend_from_slice(std::slice::from_raw_parts(
                mapped.pData.cast::<u8>().add(y * pitch),
                row,
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

    #[test]
    fn mapped_and_copied_frames_scale_identically_and_skip_padding() {
        use crate::realtime::scaler::{Scaler, H, W};
        for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let plan = Scaler::new(w, h);
            let mut raw: Vec<u8> = (0..w * h * 4)
                .map(|i| (i.wrapping_mul(113) ^ (i >> 11)) as u8)
                .collect();
            let mut expected = vec![0; W * H * 4];
            let mut actual = expected.clone();
            plan.render(&raw, plan.crop, &mut expected);
            let mut bytes = vec![9];
            let map = D3D11_MAPPED_SUBRESOURCE {
                pData: raw.as_mut_ptr().cast(),
                ..Default::default()
            };
            unsafe {
                read_rows(
                    &map,
                    w * 4,
                    w * 4,
                    h,
                    &mut bytes,
                    &mut Some(&mut |src| plan.render(src, plan.crop, &mut actual)),
                )
                .unwrap();
            }
            assert!(bytes.is_empty());
            assert!(actual == expected);
            unsafe {
                read_rows(&map, w * 4, w * 4, h, &mut bytes, &mut None).unwrap();
            }
            assert!(bytes == raw);
        }
        let mut padded = [1u8, 2, 3, 4, 99, 99, 99, 99, 5, 6, 7, 8];
        let map = D3D11_MAPPED_SUBRESOURCE {
            pData: padded.as_mut_ptr().cast(),
            ..Default::default()
        };
        let mut bytes = vec![];
        unsafe {
            read_rows(&map, 4, 8, 2, &mut bytes, &mut Some(&mut |_| panic!())).unwrap();
        }
        assert_eq!(bytes, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(unsafe { read_rows(&map, 4, 2, 2, &mut bytes, &mut None) }.is_err());
    }
    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn crop_excludes_title_and_borders_on_negative_monitor() {
        let outer = rect(-1510, -140, -490, 670);
        let client = rect(-1500, -100, -500, 660);
        let r = crop(outer, client, rect(-1499, 20, -500, 660)).unwrap();
        assert_eq!((r.left, r.top, r.right, r.bottom), (11, 160, 1010, 800));
        assert!(crop(outer, client, rect(-1501, 20, -500, 660)).is_err());
        assert!(crop(outer, client, rect(-501, 10, -501, 100)).is_err());
        assert!(crop(client, outer, client).is_err());
        assert!(!matches_size(
            outer,
            SizeInt32 {
                Width: 1020,
                Height: 811
            }
        ));
    }

    #[test]
    fn qpc_time_uses_capture_age_and_rejects_future_values() {
        let now = Instant::now();
        let at = timestamp(now, 24_000_000, 12_000_000, 19_700_000).unwrap();
        assert_eq!(now.duration_since(at), Duration::from_millis(30));
        assert!(at < now - Duration::from_millis(29));
        assert_eq!(timestamp(now, 10, 10, 10_110_000), Some(now));
        assert!(timestamp(now, 10, 10, 11_000_000).is_none());
        assert!(timestamp(now, 10, 0, 1).is_none());
        assert!(timestamp(now, 10, 10, -1).is_none());
    }

    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }

    #[test]
    #[ignore = "需要支持 WGC 的交互式 Windows 桌面，仅捕获测试进程创建的窗口"]
    fn synthetic_window() {
        unsafe {
            use std::ptr::null_mut;
            use windows::Win32::System::WinRT::RO_INIT_SINGLETHREADED;
            use windows_sys::Win32::UI::HiDpi::*;
            let old_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            assert!(!old_dpi.is_null());
            struct Dpi(DPI_AWARENESS_CONTEXT);
            impl Drop for Dpi {
                fn drop(&mut self) {
                    unsafe {
                        SetThreadDpiAwarenessContext(self.0);
                    }
                }
            }
            let _dpi = Dpi(old_dpi);
            RoInitialize(RO_INIT_SINGLETHREADED).unwrap();
            let _sta = Apartment(true);
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows_sys::core::w!("STATIC"),
                windows_sys::core::w!("WGC test"),
                WS_OVERLAPPEDWINDOW,
                48,
                48,
                360,
                240,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!hwnd.is_null());
            let _window = Window(hwnd);
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
            let mut local = RECT::default();
            let mut pt = POINT::default();
            assert_ne!(GetClientRect(hwnd, &mut local), 0);
            assert_ne!(ClientToScreen(hwnd, &mut pt), 0);
            let mut client = local;
            OffsetRect(&mut client, pt.x, pt.y);
            let mut engine = Engine::new(hwnd, client).unwrap();
            eprintln!(
                "WGC IsBorderRequired after start: {:?}",
                engine._session.0.IsBorderRequired()
            );
            let mut bytes = Vec::new();
            for (area, color, expected) in [
                (client, 0x0000ff, [0, 0, 255]),
                (
                    rect(pt.x + 17, pt.y + 19, pt.x + 118, pt.y + 70),
                    0xff0000,
                    [255, 0, 0],
                ),
            ] {
                let start = Instant::now();
                loop {
                    assert!(
                        start.elapsed() < Duration::from_millis(120),
                        "WGC 等待超时 ticks={} pending={} elapsed={:?}",
                        engine.last_ticks,
                        engine.staging.is_some(),
                        start.elapsed()
                    );
                    let dc = GetDC(hwnd);
                    assert!(!dc.is_null());
                    let brush = CreateSolidBrush(color);
                    let mut target = area;
                    OffsetRect(&mut target, -pt.x, -pt.y);
                    FillRect(dc, &local, GetStockObject(BLACK_BRUSH));
                    FillRect(dc, &target, brush);
                    DeleteObject(brush);
                    ReleaseDC(hwnd, dc);
                    GdiFlush();
                    let storage = bytes.as_ptr();
                    if let Some(at) = engine.frame(area, start, &mut bytes, &mut None).unwrap() {
                        if color == 0xff0000 {
                            assert_eq!(bytes.as_ptr(), storage, "局部回读应复用全帧缓冲");
                        }
                        assert!(at >= start && at <= Instant::now());
                        assert_eq!(
                            bytes.len(),
                            ((area.right - area.left) * (area.bottom - area.top) * 4) as usize
                        );
                        // Win11 圆角会遮住客户区角上的少量像素。局部裁剪逐像素验证全部边界。
                        let width = (area.right - area.left) as usize;
                        let height = (area.bottom - area.top) as usize;
                        if bytes.chunks_exact(4).enumerate().all(|(i, p)| {
                            let (x, y) = (i % width, i / width);
                            let corner = color == 0x0000ff
                                && (x < 12 || x + 12 >= width)
                                && (y < 12 || y + 12 >= height);
                            corner || p[..3] == expected
                        }) {
                            eprintln!("WGC {width}×{height} {:?}", start.elapsed());
                            break;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }
}
