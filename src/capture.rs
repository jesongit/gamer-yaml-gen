//! Windows Graphics Capture 窗口采集。
//!
//! 采集在后台线程运行（`start_free_threaded`），帧数据通过有界通道
//! 传给 UI 线程；通道满时丢弃旧帧（预览只需最新画面）。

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

pub type CaptureError = Box<dyn StdError + Send + Sync>;

/// 采集线程 → UI 线程的消息。
#[derive(Debug)]
pub enum FrameMsg {
    /// 一帧 RGBA8 像素（无行填充）。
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
}

impl GraphicsCaptureApiHandler for CaptureHandler {
    type Flags = SyncSender<FrameMsg>;
    type Error = CaptureError;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { tx: ctx.flags })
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
        let mut rgba = Vec::with_capacity(bytes.len());
        rgba.extend_from_slice(bytes);
        // 通道满则丢弃这一帧，不阻塞采集线程
        let _ = self.tx.try_send(FrameMsg::Frame { w, h, rgba });
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        let _ = self.tx.try_send(FrameMsg::Closed);
        Ok(())
    }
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
            tx,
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
                    tx,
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
