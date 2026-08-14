//! Windows Graphics Capture 窗口采集。
//!
//! 采集在后台线程运行（`start_free_threaded`），帧数据通过有界通道
//! 传给 UI 线程；通道满时丢弃旧帧（预览只需最新画面）。
//!
//! WGC 采集到的画面是**包含标题栏和边框在内的整个窗口**。为了让坐标
//! 相对游戏客户区（不带标题栏的画面）计算，这里在发送前把每帧裁剪到
//! 窗口客户区：用 GetWindowRect / GetClientRect / ClientToScreen 求出
//! 客户区在整窗画面中的位置，再按该矩形裁剪像素。

use std::error::Error as StdError;
use std::ffi::c_void;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Duration;

use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};

pub type CaptureError = Box<dyn StdError + Send + Sync>;

/// 采集线程 → UI 线程的消息。
#[derive(Debug)]
pub enum FrameMsg {
    /// 一帧 RGBA8 像素（无行填充），**已裁剪到窗口客户区**（不含标题栏/边框）。
    Frame { w: u32, h: u32, rgba: Vec<u8> },
    /// 目标窗口已关闭，采集会话结束。
    Closed,
}

/// 一个进行中的窗口采集会话。
pub struct CaptureSession {
    pub rx: Receiver<FrameMsg>,
    control: CaptureControl<CaptureHandler, CaptureError>,
}

/// 采集回调处理器（运行在采集线程）。
pub struct CaptureHandler {
    tx: SyncSender<FrameMsg>,
    hwnd: isize,
}

impl GraphicsCaptureApiHandler for CaptureHandler {
    type Flags = (SyncSender<FrameMsg>, isize);
    type Error = CaptureError;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        let (tx, hwnd) = ctx.flags;
        Ok(Self { tx, hwnd })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut Frame,
        _capture_control: InternalCaptureControl,
    ) -> Result<(), Self::Error> {
        let w = frame.width();
        let h = frame.height();
        let buffer = frame.buffer()?;
        let mut tmp = Vec::new();
        let bytes = buffer.as_nopadding_buffer(&mut tmp);

        // 求出客户区在整窗画面中的矩形（可能因窗口尺寸/位置变化而逐帧变化）
        let (cw, ch, rgba) = crop_to_client(self.hwnd, w, h, bytes);

        // 通道满则丢弃这一帧，不阻塞采集线程
        let _ = self.tx.try_send(FrameMsg::Frame { w: cw, h: ch, rgba });
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let _ = self.tx.try_send(FrameMsg::Closed);
        Ok(())
    }
}

/// 把整窗画面裁剪到窗口客户区。
///
/// 返回裁剪后的 (宽, 高, RGBA 像素)。任何一步失败或矩形非法时
/// 回退为整帧（与旧行为一致，坐标仍相对整窗画面）。
fn crop_to_client(hwnd: isize, fw: u32, fh: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let hwnd = hwnd as *mut c_void;
    let mut wr: RECT = unsafe { std::mem::zeroed() };
    let mut cr: RECT = unsafe { std::mem::zeroed() };
    let mut origin = POINT { x: 0, y: 0 };
    let ok = unsafe {
        GetWindowRect(hwnd, &mut wr) != 0
            && GetClientRect(hwnd, &mut cr) != 0
            && ClientToScreen(hwnd, &mut origin) != 0
    };
    if !ok {
        return (fw, fh, rgba.to_vec());
    }

    let left = (origin.x - wr.left).max(0) as u32;
    let top = (origin.y - wr.top).max(0) as u32;
    let cw = ((cr.right - cr.left).max(0) as u32).min(fw.saturating_sub(left));
    let ch = ((cr.bottom - cr.top).max(0) as u32).min(fh.saturating_sub(top));
    if cw == 0 || ch == 0 || left >= fw || top >= fh {
        return (fw, fh, rgba.to_vec());
    }

    let mut out = Vec::with_capacity(cw as usize * ch as usize * 4);
    for y in top..top + ch {
        let start = ((y as usize * fw as usize + left as usize) * 4) as usize;
        let end = start + cw as usize * 4;
        out.extend_from_slice(&rgba[start..end]);
    }
    (cw, ch, out)
}

impl CaptureSession {
    /// 开始采集指定 HWND 的窗口。失败时返回可读的错误信息。
    pub fn start(hwnd: isize) -> Result<Self, String> {
        // 画面中不采集光标（部分旧系统不支持该设置，届时回退默认）
        let cursor = if GraphicsCaptureApi::is_cursor_settings_supported().unwrap_or(false) {
            CursorCaptureSettings::WithoutCursor
        } else {
            CursorCaptureSettings::Default
        };

        let (tx, rx) = mpsc::sync_channel(2);
        let settings = Settings::new(
            Window::from_raw_hwnd(hwnd as *mut c_void),
            cursor,
            DrawBorderSettings::Default,
            SecondaryWindowSettings::Default,
            // 限制帧更新频率约 30fps
            MinimumUpdateIntervalSettings::Custom(Duration::from_millis(33)),
            DirtyRegionSettings::Default,
            ColorFormat::Rgba8,
            (tx, hwnd),
        );

        let control = match CaptureHandler::start_free_threaded(settings) {
            Ok(c) => c,
            Err(_first_err) => {
                // 旧系统可能不支持 MinUpdateInterval，退回默认配置重试
                let (tx, _rx) = mpsc::sync_channel(2);
                let settings = Settings::new(
                    Window::from_raw_hwnd(hwnd as *mut c_void),
                    cursor,
                    DrawBorderSettings::Default,
                    SecondaryWindowSettings::Default,
                    MinimumUpdateIntervalSettings::Default,
                    DirtyRegionSettings::Default,
                    ColorFormat::Rgba8,
                    (tx, hwnd),
                );
                CaptureHandler::start_free_threaded(settings).map_err(|e| e.to_string())?
            }
        };
        Ok(Self { rx, control })
    }

    /// 采集线程是否已自行退出（例如目标窗口被关闭）。
    pub fn is_finished(&self) -> bool {
        self.control.is_finished()
    }

    /// 请求停止采集并等待采集线程退出。
    pub fn stop(self) {
        let _ = self.control.stop();
    }
}
