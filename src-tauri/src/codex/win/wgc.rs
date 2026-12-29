//! 只捕获调用方已验证的 HWND。client 和 area 均为屏幕物理像素坐标。
use super::capture_watch;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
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
                IDXGIDevice, IDXGIDevice2, DXGI_ERROR_WAS_STILL_DRAWING,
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
            let _step = capture_watch::stage("wgc_uninitialize");
            unsafe { RoUninitialize() }
        }
    }
}

// 初始化中途失败也关闭已创建的会话、帧池和帧。
struct Close<T: Interface>(T, &'static str);
impl<T: Interface> Drop for Close<T> {
    fn drop(&mut self) {
        let _step = capture_watch::stage(self.1);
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

fn same_rect(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

#[derive(Clone, Copy)]
struct Bounds {
    item: RECT,
    // 部分 Win10 窗口的捕获项含不可见边框，帧内容只覆盖 DWM 可见边界。
    visible: Option<RECT>,
}
impl Bounds {
    fn from_window(window: RECT, dwm: Option<RECT>, client: RECT, size: SizeInt32) -> Option<Self> {
        if !matches_size(window, size) || !contains(window, client) {
            return None;
        }
        Some(Self {
            item: window,
            visible: dwm
                .filter(|&r| contains(window, r) && contains(r, client) && !matches_size(r, size)),
        })
    }

    fn unchanged(self, other: Self) -> bool {
        same_rect(self.item, other.item)
            && match (self.visible, other.visible) {
                (Some(a), Some(b)) => same_rect(a, b),
                (None, None) => true,
                _ => false,
            }
    }

    fn content_origin(
        self,
        size: SizeInt32,
        locked: &OnceLock<SizeInt32>,
    ) -> Result<RECT, &'static str> {
        let origin = if matches_size(self.item, size) {
            self.item
        } else {
            self.visible
                .filter(|&r| matches_size(r, size))
                .ok_or("content_size_mismatch")?
        };
        // 共享同一帧池的读取方必须始终使用相同的坐标系。
        if *locked.get_or_init(|| size) != size {
            return Err("content_changed");
        }
        Ok(origin)
    }
}

unsafe fn bounds(hwnd: HWND, client: RECT, size: SizeInt32) -> Result<Bounds, &'static str> {
    let mut r = RECT::default();
    let dwm = (DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS as u32,
        (&mut r as *mut RECT).cast(),
        size_of::<RECT>() as u32,
    ) >= 0)
        .then_some(r);
    if let Some(item) = dwm.filter(|&r| matches_size(r, size) && contains(r, client)) {
        return Ok(Bounds {
            item,
            visible: None,
        });
    }
    if GetWindowRect(hwnd, &mut r) != 0 {
        if let Some(bounds) = Bounds::from_window(r, dwm, client, size) {
            return Ok(bounds);
        }
    }
    if matches_size(client, size) && contains(client, client) {
        return Ok(Bounds {
            item: client,
            visible: None,
        });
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

// Consumers share the GPU frame only. Each owns its own cursor, crop, staging
// texture and deadline. No frame or CPU copy survives the last subscriber.
#[derive(Default)]
struct Latest {
    ticks: i64,
    captured: Option<Instant>,
    gap: Option<Duration>,
    frame: Option<Arc<Close<Direct3D11CaptureFrame>>>,
    failed: bool,
}
impl Latest {
    fn publish(&mut self, ticks: i64, at: Instant) -> bool {
        if ticks <= self.ticks || self.captured.is_some_and(|old| at <= old) {
            return false;
        }
        self.ticks = ticks;
        self.gap = self.captured.map(|old| at.saturating_duration_since(old));
        self.captured = Some(at);
        true
    }
    fn ready(&self, last: i64) -> bool {
        self.failed || self.ticks > last
    }
}
#[derive(Default)]
struct Inbox {
    dequeue: Mutex<()>,
    latest: Mutex<Latest>,
    changed: Condvar,
}
impl Inbox {
    fn arrived(
        &self,
        pool: &Direct3D11CaptureFramePool,
        frequency: i64,
        window: usize,
    ) -> windows::core::Result<()> {
        // 保留取帧和发布时间的顺序。释放旧帧时不持有取帧锁，避免 Close 等待回调。
        let frame;
        let _step = capture_watch::stage("wgc_dequeue_lock");
        let guard = self.dequeue.lock().unwrap_or_else(|e| e.into_inner());
        let _step = capture_watch::stage("wgc_dequeue");
        let began = Instant::now();
        frame = match pool.TryGetNextFrame() {
            Ok(f) => Close(f, "wgc_close_frame"),
            Err(e) if e.code().is_ok() => return Ok(()),
            Err(e) => return Err(e),
        };
        #[cfg(not(test))]
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } as usize
            != window
        {
            let mut state = self.latest.lock().unwrap_or_else(|e| e.into_inner());
            state.failed = true;
            let old = state.frame.take();
            drop(state);
            drop(guard);
            self.changed.notify_all();
            drop(old);
            return Ok(());
        }
        #[cfg(test)]
        let _ = window;
        let ticks = frame.0.SystemRelativeTime()?.Duration;
        let now = Instant::now();
        let mut counter = 0;
        unsafe {
            QueryPerformanceCounter(&mut counter)?;
        }
        // Freeze the age on arrival. A predicted presentation time must not
        // make a frame captured before a later action look new at read time.
        let Some(at) = timestamp(now, counter, frequency, ticks) else {
            return Ok(());
        };
        let mut state = self.latest.lock().unwrap_or_else(|e| e.into_inner());
        if !state.failed && state.publish(ticks, at.min(began)) {
            let old = state.frame.replace(Arc::new(frame));
            drop(state);
            drop(guard);
            self.changed.notify_all();
            drop(old);
        }
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    window: usize,
    pid: u32,
    rect: [i32; 4],
}
struct Stream {
    identity: Identity,
    frequency: i64,
    bounds: Bounds,
    size: SizeInt32,
    content: OnceLock<SizeInt32>,
    token: i64,
    inbox: Arc<Inbox>,
    _session: Close<GraphicsCaptureSession>,
    pool: Close<Direct3D11CaptureFramePool>,
    _item: GraphicsCaptureItem,
    context: Mutex<ID3D11DeviceContext>,
    device: ID3D11Device,
}
impl Stream {
    unsafe fn verify_bounds(&self, hwnd: HWND, client: RECT) -> Result<(), &'static str> {
        let current = bounds(hwnd, client, self.size)?;
        if !self.bounds.unchanged(current)
            || (self.bounds.visible.is_some() && !same_rect(super::client_on_screen(hwnd)?, client))
        {
            return Err("WGC 窗口位置已变化");
        }
        Ok(())
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        let _step = capture_watch::stage("wgc_unsubscribe");
        let _ = self.pool.0.RemoveFrameArrived(self.token);
    }
}

pub(super) const OPEN_BUSY: &str = "等待共享 WGC 会话初始化超时";
// None 仅表示已有一个创建者。锁只保护登记和发布，不跨系统调用或最后一个 Arc 的销毁。
struct Shared<T> {
    current: Mutex<Option<Weak<T>>>,
    changed: Condvar,
}
enum Claim<'a, T> {
    Existing(Arc<T>),
    Create(Opening<'a, T>),
}
struct Opening<'a, T> {
    shared: &'a Shared<T>,
    stream: Weak<T>,
}
impl<T> Drop for Opening<'_, T> {
    fn drop(&mut self) {
        // 初始化失败也唤醒等待者，下一次允许重新建流。
        *self
            .shared
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(std::mem::take(&mut self.stream));
        self.shared.changed.notify_all();
    }
}
impl<T> Shared<T> {
    const fn new() -> Self {
        Self {
            current: Mutex::new(Some(Weak::new())),
            changed: Condvar::new(),
        }
    }
    fn claim(&self, wait: Duration) -> Result<Claim<'_, T>, &'static str> {
        let slot = self.current.lock().unwrap_or_else(|e| e.into_inner());
        let (mut slot, _) = self
            .changed
            .wait_timeout_while(slot, wait, |v| v.is_none())
            .unwrap_or_else(|e| e.into_inner());
        if let Some(stream) = slot.as_ref().ok_or(OPEN_BUSY)?.upgrade() {
            return Ok(Claim::Existing(stream));
        }
        *slot = None;
        Ok(Claim::Create(Opening {
            shared: self,
            stream: Weak::new(),
        }))
    }
    fn retire(&self, stream: &Arc<T>) {
        let mut slot = self.current.lock().unwrap_or_else(|e| e.into_inner());
        if slot
            .as_ref()
            .is_some_and(|s| s.as_ptr() == Arc::as_ptr(stream))
        {
            *slot = Some(Weak::new());
        }
    }
}
static ACTIVE: Shared<Stream> = Shared::new();
// One auto-reset event per reader, signaled after the pending GPU copy. The
// nonblocking Map remains authoritative even after a delayed or stale signal.
struct Completion {
    device: IDXGIDevice2,
    event: OwnedHandle,
    armed: bool,
}
impl Completion {
    fn new(dxgi: &IDXGIDevice) -> Option<Self> {
        let device = dxgi.cast().ok()?;
        let h = unsafe {
            windows_sys::Win32::System::Threading::CreateEventW(
                std::ptr::null(),
                0,
                0,
                std::ptr::null(),
            )
        };
        if h.is_null() {
            return None;
        }
        Some(Self {
            device,
            event: unsafe { OwnedHandle::from_raw_handle(h) },
            armed: false,
        })
    }
    fn wait(&mut self, budget: Duration) -> bool {
        if !self.armed {
            if unsafe {
                self.device
                    .EnqueueSetEvent(windows::Win32::Foundation::HANDLE(
                        self.event.as_raw_handle(),
                    ))
            }
            .is_err()
            {
                return false;
            }
            self.armed = true;
        }
        let result = unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(
                self.event.as_raw_handle(),
                budget.as_millis() as u32,
            )
        };
        if result == windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
            self.armed = false;
            return true;
        }
        result == windows_sys::Win32::Foundation::WAIT_TIMEOUT
    }
}
struct Mapping<'a>(&'a Mutex<ID3D11DeviceContext>, &'a ID3D11Texture2D);
impl Drop for Mapping<'_> {
    fn drop(&mut self) {
        let _step = capture_watch::stage("wgc_unmap");
        unsafe {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .Unmap(self.1, 0)
        }
    }
}
pub(super) struct Engine {
    hwnd: HWND,
    client: RECT,
    last_ticks: i64,
    request: Option<Instant>,
    completion: Option<Completion>,
    pub(super) received: Option<Instant>,
    pub(super) trace: Option<crate::diagnostics::WgcTrace>,
    staging: Option<Staging>,
    stream: Arc<Stream>,
    _apartment: Apartment,
}
impl Engine {
    pub(super) fn wait(&mut self, remaining: Duration) -> bool {
        use crate::timing::capture::{WGC_EVENT_WAIT, WGC_GPU_WAIT, WGC_POLL};
        let _step = capture_watch::stage("wgc_wait_frame");
        let began = self.trace.as_ref().map(|_| Instant::now());
        let mut budget = remaining.min(WGC_POLL);
        let mut event = false;
        let mut waited = false;
        if self.received.is_none() {
            let inbox = &self.stream.inbox;
            budget = remaining.min(WGC_EVENT_WAIT);
            let state = inbox.latest.lock().unwrap_or_else(|e| e.into_inner());
            let (state, _) = inbox
                .changed
                .wait_timeout_while(state, budget, |s| !s.ready(self.last_ticks))
                .unwrap_or_else(|e| e.into_inner());
            if state.ready(self.last_ticks) {
                if let Some(t) = &mut self.trace {
                    t.event_signals += 1;
                }
            }
            event = true;
            waited = true;
        } else if let Some(gpu) = &mut self.completion {
            let timeout = remaining.min(WGC_GPU_WAIT);
            if timeout.as_millis() > 0 && gpu.wait(timeout) {
                if let Some(t) = &mut self.trace {
                    t.gpu_waits += 1;
                }
                budget = timeout;
                waited = true;
            }
        }
        if !waited {
            std::thread::sleep(budget);
        }
        if let (Some(t), Some(began)) = (&mut self.trace, began) {
            t.max_wake_delay_us = t
                .max_wake_delay_us
                .max(began.elapsed().saturating_sub(budget).as_micros() as u64);
        }
        event
    }

    // A delayed callback may still be queued with a future presentation time.
    // Publish any outstanding pool frames to other subscribers before setting
    // a strict action boundary. It never clears the shared frame or their cursors.
    pub(super) fn fence(&self) -> Result<Instant, &'static str> {
        let _step = capture_watch::stage("wgc_fence");
        let s = &self.stream;
        for _ in 0..3 {
            let before = s
                .inbox
                .latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ticks;
            s.inbox
                .arrived(&s.pool.0, s.frequency, s.identity.window)
                .map_err(|_| "WGC 取帧失败")?;
            if s.inbox
                .latest
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ticks
                == before
            {
                break;
            }
        }
        Ok(Instant::now())
    }
    pub(super) fn retire(&self) {
        ACTIVE.retire(&self.stream);
    }
    fn attach(hwnd: HWND, client: RECT, stream: Arc<Stream>, apartment: Apartment) -> Self {
        let _step = capture_watch::stage("wgc_attach");
        let completion = stream
            .device
            .cast::<IDXGIDevice>()
            .ok()
            .and_then(|d| Completion::new(&d));
        Self {
            hwnd,
            client,
            last_ticks: 0,
            request: None,
            received: None,
            completion,
            trace: None,
            staging: None,
            stream,
            _apartment: apartment,
        }
    }
    pub(super) unsafe fn new(hwnd: HWND, client: RECT) -> Result<Self, &'static str> {
        Self::open(hwnd, client, |size| size)
    }
    unsafe fn open(
        hwnd: HWND,
        client: RECT,
        pool_size: impl FnOnce(SizeInt32) -> SizeInt32,
    ) -> Result<Self, &'static str> {
        let _step = capture_watch::stage("wgc_initialize");
        let apartment = match RoInitialize(RO_INIT_MULTITHREADED) {
            Ok(()) => Apartment(true),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Apartment(false),
            _ => return Err("WGC 初始化 WinRT 失败"),
        };
        let mut pid = 0;
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return Err("WGC 窗口已失效");
        }
        let identity = Identity {
            window: hwnd as usize,
            pid,
            rect: [client.left, client.top, client.right, client.bottom],
        };
        let started = Instant::now();
        let mut opening = loop {
            let _step = capture_watch::stage("wgc_open_wait");
            let remaining = crate::timing::capture::WGC_MANUAL_WAIT
                .checked_sub(started.elapsed())
                .ok_or(OPEN_BUSY)?;
            let stream = match ACTIVE.claim(remaining)? {
                Claim::Create(opening) => break opening,
                Claim::Existing(stream) => stream,
            };
            if stream.identity != identity
                || stream
                    .inbox
                    .latest
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .failed
            {
                ACTIVE.retire(&stream);
                continue;
            }
            let _step = capture_watch::stage("wgc_verify_bounds");
            stream.verify_bounds(hwnd, client)?;
            return Ok(Self::attach(hwnd, client, stream, apartment));
        };
        let _step = capture_watch::stage("wgc_create_item");
        let mut frequency = 0;
        QueryPerformanceFrequency(&mut frequency).map_err(|_| "WGC 读取时钟频率失败")?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|_| "WGC 窗口捕获接口不可用")?;
        let item: GraphicsCaptureItem = interop
            .CreateForWindow(windows::Win32::Foundation::HWND(hwnd))
            .map_err(|_| "WGC 创建窗口捕获项失败")?;
        let size = pool_size(item.Size().map_err(|_| "WGC 获取窗口尺寸失败")?);
        let bounds = bounds(hwnd, client, size)?;
        let _step = capture_watch::stage("wgc_create_device");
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
        // The free-threaded pool retains its own device reference. Keep the local
        // WinRT interface on this apartment and release it without closing the pool device.
        let direct = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)
            .and_then(|d| d.cast::<IDirect3DDevice>())
            .map_err(|_| "WGC 转换 WinRT 设备失败")?;
        let _step = capture_watch::stage("wgc_create_pool");
        let pool = Close(
            Direct3D11CaptureFramePool::CreateFreeThreaded(
                &direct,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                3,
                size,
            )
            .map_err(|_| "WGC 创建帧池失败")?,
            "wgc_close_pool",
        );
        let _step = capture_watch::stage("wgc_create_session");
        let session = Close(
            pool.0
                .CreateCaptureSession(&item)
                .map_err(|_| "WGC 创建会话失败")?,
            "wgc_close_session",
        );
        session
            .0
            .SetIsCursorCaptureEnabled(false)
            .map_err(|_| "WGC 禁用光标失败")?;
        // Apply before starting every session, including short-lived screenshots.
        // Older Windows versions may lack this property. Windows policy or another
        // capturer may still require a border. Neither is a capture failure.
        let _ = session.0.SetIsBorderRequired(false);
        let inbox = Arc::new(Inbox::default());
        let sink = Arc::downgrade(&inbox);
        let handler =
            TypedEventHandler::<Direct3D11CaptureFramePool, windows::core::IInspectable>::new(
                move |sender, _| {
                    if let (Some(inbox), Some(pool)) = (sink.upgrade(), sender.as_ref()) {
                        if inbox.arrived(pool, frequency, identity.window).is_err() {
                            inbox
                                .latest
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .failed = true;
                            inbox.changed.notify_all();
                        }
                    }
                    Ok(())
                },
            );
        let token = pool
            .0
            .FrameArrived(&handler)
            .map_err(|_| "WGC 无法订阅帧事件")?;
        let stream = Arc::new(Stream {
            identity,
            frequency,
            bounds,
            size,
            content: OnceLock::new(),
            inbox,
            token,
            _session: session,
            pool,
            _item: item,
            context: Mutex::new(context),
            device,
        });
        let _step = capture_watch::stage("wgc_start");
        stream
            ._session
            .0
            .StartCapture()
            .map_err(|_| "WGC 启动捕获失败")?;
        opening.stream = Arc::downgrade(&stream);
        drop(opening);
        Ok(Self::attach(hwnd, client, stream, apartment))
    }

    pub(super) unsafe fn frame(
        &mut self,
        area: RECT,
        not_before: Instant,
        bytes: &mut Vec<u8>,
        direct: &mut Option<&mut dyn FnMut(&[u8])>,
    ) -> Result<Option<Instant>, &'static str> {
        let _step = capture_watch::stage("wgc_frame");
        if self.request.replace(not_before) != Some(not_before) {
            if let Some(stage) = &mut self.staging {
                stage.pending = None;
            }
        }
        // 优先完成同一次调用的 GPU 回读，否则高帧率下每次轮询都可能覆盖未完成的拷贝。
        let pending = self.staging.as_mut().is_some_and(|stage| {
            stage.pending = stage.pending.filter(|(requested, at)| {
                *at >= not_before && contains(*requested, area) && contains(area, *requested)
            });
            stage.pending.is_some()
        });
        if !pending {
            let state = self
                .stream
                .inbox
                .latest
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if state.failed {
                return Err("WGC 取帧失败");
            }
            if !state.ready(self.last_ticks) {
                if let Some(t) = &mut self.trace {
                    t.empty_polls += 1;
                }
                return Ok(None);
            }
            self.last_ticks = state.ticks;
            let at = state.captured.ok_or("WGC 缺少帧时间")?;
            if let Some(t) = &mut self.trace {
                t.frame_gap_us = state.gap.map(|v| v.as_micros() as u64);
                if t.queued_age_us.is_none() {
                    t.queued_age_us = Some(at.elapsed().as_micros() as u64);
                }
            }
            if at < not_before {
                if let Some(t) = &mut self.trace {
                    t.drained += 1;
                    t.rejected_time += 1;
                }
                return Ok(None);
            }
            let frame = state.frame.clone().ok_or("WGC 缺少帧")?;
            drop(state);
            self.received = Some(Instant::now());
            if let Some(t) = &mut self.trace {
                t.fresh_at_us = Some(not_before.elapsed().as_micros() as u64);
            }
            let content = frame.0.ContentSize().map_err(|_| "WGC 读取帧尺寸失败")?;
            let origin = self
                .stream
                .bounds
                .content_origin(content, &self.stream.content)
                .map_err(|reason| {
                    if let Some(t) = &mut self.trace {
                        t.geometry = Some(reason);
                    }
                    "WGC 帧尺寸已变化"
                })?;
            if content != self.stream.size {
                if let Some(t) = &mut self.trace {
                    t.geometry = Some("dwm_content");
                }
            }
            let region = crop(origin, self.client, area)?;
            self.copy(&frame.0, content, region, area, at)?;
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
        // 每次回读（含 GPU 忙后的重试）都重新核对，窗口变化时不交付旧裁剪结果。
        self.stream
            .verify_bounds(self.hwnd, self.client)
            .inspect_err(|_| {
                if let Some(t) = &mut self.trace {
                    t.geometry = Some("bounds_changed");
                }
            })?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let _step = capture_watch::stage("wgc_context_lock");
        let context = self
            .stream
            .context
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _step = capture_watch::stage("wgc_map");
        let result = context.Map(
            &stage.texture,
            0,
            D3D11_MAP_READ,
            D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
            Some(&mut mapped),
        );
        drop(context);
        match result {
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
        let _step = capture_watch::stage("wgc_readback");
        let _mapping = Mapping(&self.stream.context, &stage.texture);
        let (width, height) = stage.size;
        let row = width as usize * 4;
        let pitch = mapped.RowPitch as usize;
        read_rows(&mapped, row, pitch, height as usize, bytes, direct)?;
        Ok(Some(at))
    }

    unsafe fn copy(
        &mut self,
        frame: &Direct3D11CaptureFrame,
        content: SizeInt32,
        region: D3D11_BOX,
        area: RECT,
        at: Instant,
    ) -> Result<(), &'static str> {
        let _step = capture_watch::stage("wgc_texture");
        let surface = frame.Surface().map_err(|_| "WGC 读取帧表面失败")?;
        let access: IDirect3DDxgiInterfaceAccess =
            surface.cast().map_err(|_| "WGC 获取 DXGI 接口失败")?;
        let texture: ID3D11Texture2D = access.GetInterface().map_err(|_| "WGC 获取源纹理失败")?;
        let mut source = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut source);
        if source.Format != DXGI_FORMAT_B8G8R8A8_UNORM
            || source.SampleDesc.Count != 1
            || source.Width < content.Width as u32
            || source.Height < content.Height as u32
            || region.right > content.Width as u32
            || region.bottom > content.Height as u32
        {
            if let Some(t) = &mut self.trace {
                t.geometry = Some("invalid_texture");
            }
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
            self.stream
                .device
                .CreateTexture2D(&desc, None, Some(&mut dst))
                .map_err(|_| "WGC 创建回读纹理失败")?;
            self.staging = Some(Staging {
                texture: dst.ok_or("WGC 缺少回读纹理")?,
                size,
                pending: None,
            });
        }
        let stage = self.staging.as_mut().ok_or("WGC 回读纹理不可用")?;
        let _step = capture_watch::stage("wgc_context_lock");
        let context = self
            .stream
            .context
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _step = capture_watch::stage("wgc_copy");
        context.CopySubresourceRegion(&stage.texture, 0, 0, 0, 0, &texture, 0, Some(&region));
        context.Flush();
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
    fn stalled_creator_does_not_hold_the_registry_or_spawn_another_stream() {
        let shared = Shared::<u32>::new();
        let Claim::Create(mut opening) = shared.claim(Duration::ZERO).unwrap() else {
            panic!("first reader should create the stream");
        };
        assert!(shared.current.try_lock().is_ok());
        let timeout = Duration::from_millis(5);
        assert!(matches!(shared.claim(timeout), Err(OPEN_BUSY)));
        let stream = Arc::new(1);
        opening.stream = Arc::downgrade(&stream);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| shared.claim(Duration::from_secs(1)));
            drop(opening);
            let Claim::Existing(reused) = peer.join().unwrap().unwrap() else {
                panic!("a subscriber must reuse the original stream");
            };
            assert!(Arc::ptr_eq(&reused, &stream));
        });
        shared.retire(&stream);
        let Claim::Create(failed) = shared.claim(Duration::ZERO).unwrap() else {
            panic!("retired stream should not be reused");
        };
        // 旧流的晚到退出不能撤掉新创建者，初始化失败则必须允许下次重试。
        shared.retire(&stream);
        assert!(matches!(shared.claim(Duration::ZERO), Err(OPEN_BUSY)));
        drop(failed);
        assert!(matches!(shared.claim(Duration::ZERO), Ok(Claim::Create(_))));
    }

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

    fn size(width: i32, height: i32) -> SizeInt32 {
        SizeInt32 {
            Width: width,
            Height: height,
        }
    }

    #[test]
    fn win10_window_pool_crops_full_client_and_subregions_from_visible_pixels() {
        // 两组尺寸取自 Win10 19045 的游戏与对照窗口，位置用负坐标覆盖副屏。
        for (width, height, inset, title) in [(1280, 720, 8, 38), (550, 192, 9, 39)] {
            let client = rect(-1500, -30, -1500 + width, -30 + height);
            let visible = rect(
                client.left - 1,
                client.top - title,
                client.right + 1,
                client.bottom + 1,
            );
            let window = rect(
                visible.left - inset,
                visible.top,
                visible.right + inset,
                visible.bottom + inset,
            );
            let pool = size(width + 2 + inset * 2, height + title + 1 + inset);
            let content = size(width + 2, height + title + 1);
            let b = Bounds::from_window(window, Some(visible), client, pool).unwrap();
            let locked = OnceLock::new();
            let origin = b.content_origin(content, &locked).unwrap();
            let full = crop(origin, client, client).unwrap();
            assert_eq!(
                (full.left, full.top, full.right, full.bottom),
                (1, title as u32, 1 + width as u32, (title + height) as u32)
            );
            let roi = rect(
                client.right - 40,
                client.bottom - 20,
                client.right,
                client.bottom,
            );
            let patch = crop(b.content_origin(content, &locked).unwrap(), client, roi).unwrap();
            assert_eq!(
                (patch.left, patch.top, patch.right, patch.bottom),
                (full.right - 40, full.bottom - 20, full.right, full.bottom)
            );
            assert!(matches!(
                b.content_origin(pool, &locked),
                Err("content_changed")
            ));
            // 原本即返回整窗帧的会话保留整窗原点，不能中途切换坐标系。
            let normal = OnceLock::new();
            assert!(same_rect(b.content_origin(pool, &normal).unwrap(), window));
            assert!(b.content_origin(content, &normal).is_err());
        }
    }

    #[test]
    fn smaller_frame_needs_exact_stable_dwm_bounds_around_entire_client() {
        let window = rect(0, 0, 1298, 767);
        let visible = rect(8, 0, 1290, 759);
        let client = rect(9, 38, 1289, 758);
        let pool = size(1298, 767);
        let content = size(1282, 759);
        let b = Bounds::from_window(window, Some(visible), client, pool).unwrap();
        let locked = OnceLock::new();
        for invalid in [
            size(1281, 759),
            size(1282, 760),
            size(1280, 720),
            size(1299, 767),
            size(0, 0),
        ] {
            assert!(matches!(
                b.content_origin(invalid, &locked),
                Err("content_size_mismatch")
            ));
        }
        assert!(locked.get().is_none());
        for dwm in [
            None,
            Some(rect(8, -1, 1290, 758)),
            Some(rect(10, 0, 1292, 759)),
        ] {
            let invalid = Bounds::from_window(window, dwm, client, pool).unwrap();
            assert!(invalid.content_origin(content, &locked).is_err());
            assert!(!b.unchanged(invalid));
        }
        assert!(Bounds::from_window(window, Some(visible), client, content).is_none());
        let moved = Bounds::from_window(window, Some(rect(9, 0, 1291, 759)), client, pool).unwrap();
        assert!(!b.unchanged(moved));
        assert!(b.unchanged(b));
        assert!(crop(visible, client, rect(8, 38, 1289, 758)).is_err());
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
    fn subscribers_have_independent_cursors_and_no_replay() {
        let mut latest = Latest::default();
        let now = Instant::now();
        let mut first = 0;
        let second = 0;
        assert!(!latest.ready(first));
        assert!(latest.publish(10, now));
        assert!(latest.ready(first));
        first = latest.ticks;
        assert!(!latest.ready(first));
        assert!(latest.ready(second));
        assert!(!latest.publish(9, now));
        assert!(!latest.publish(10, now));
        assert!(!latest.publish(11, now - Duration::from_millis(1)));
        assert!(latest.publish(12, now + Duration::from_millis(16)));
        assert!(latest.ready(first));
        assert_eq!(latest.gap, Some(Duration::from_millis(16)));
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
            let mut window = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut window), 0);
            let outer = size(window.right - window.left, window.bottom - window.top);
            // 再按整窗分配帧池，复现 Win10 大纹理承载较小内容的路径，画面仍由 WGC 采集。
            for outer_pool in [false, true] {
                let mut engine = if outer_pool {
                    Engine::open(hwnd, client, |_| outer).unwrap()
                } else {
                    Engine::new(hwnd, client).unwrap()
                };
                engine.trace = Some(Default::default());
                eprintln!(
                    "WGC IsBorderRequired after start: {:?}",
                    engine.stream._session.0.IsBorderRequired()
                );
                let peer = Engine::new(hwnd, client).unwrap();
                assert!(Arc::ptr_eq(&engine.stream, &peer.stream));
                drop(peer);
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
                        if let Some(at) = engine.frame(area, start, &mut bytes, &mut None).unwrap()
                        {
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
                                let stream = &engine.stream;
                                let content = *stream.content.get().unwrap();
                                let geometry = engine.trace.as_ref().unwrap().geometry;
                                assert_eq!(
                                    geometry,
                                    (content != stream.size).then_some("dwm_content")
                                );
                                eprintln!("WGC pool={:?} content={content:?} geometry={geometry:?} {width}×{height} {:?}", stream.size, start.elapsed());
                                break;
                            }
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            }
        }
    }
}
