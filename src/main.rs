// 声明为 GUI 子系统：双击启动时不显示黑色控制台窗口
#![windows_subsystem = "windows"]

//! 窗口操作 YAML 配置生成器
//!
//! 顶部：选择目标窗口；左下：Windows Graphics Capture 实时预览；
//! 右下：在预览区点击 / 拖拽自动追加生成的 YAML 配置。
//!
//! 点击生成：`- tap: [x, y]`
//! 拖拽生成：`- swipe: [[x1, y1], [x2, y2]]`
//! 坐标均为 0~1 的相对比例（相对窗口客户区画面，已自动去掉标题栏/边框）。

mod capture;
mod fonts;
mod window_list;

use std::error::Error;

use capture::{CaptureSession, FrameMsg};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

/// 拖拽距离小于该值（屏幕像素）视为点击。
const DRAG_THRESHOLD_PX: f32 = 5.0;

/// 软件窗口最小尺寸（与 with_min_inner_size 一致，egui 点）。
const MIN_WIN_W: f32 = 960.0;
const MIN_WIN_H: f32 = 600.0;

/// 诊断输出：有控制台（从终端启动）时打印到 stdout；
/// 无控制台（GUI 子系统，直接双击）时写入 window-yaml-gen.log，避免 println 崩溃。
fn out(msg: &str) {
    use std::io::Write;
    let mut stdout = std::io::stdout();
    if stdout.write_all(msg.as_bytes()).and_then(|_| stdout.flush()).is_err() {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("gamer-yaml-gen.log")
        {
            let _ = f.write_all(msg.as_bytes());
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();

    // 仅列出可采集的窗口并退出（调试用）
    if args.iter().any(|a| a == "--list-windows") {
        for (i, w) in window_list::list_windows().iter().enumerate() {
            out(&format!("{:>3}  hwnd={:#018x}  {}\n", i, w.hwnd as u64, w.title));
        }
        return Ok(());
    }

    // 自检：采集一个窗口的一帧并保存为 PNG（验证 WGC 管线）
    if args.iter().any(|a| a == "--selftest") {
        return self_test();
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("窗口操作 YAML 生成器")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };

    eframe::run_native(
        "gamer-yaml-gen",
        options,
        Box::new(|cc| Ok(Box::new(GenApp::new(cc)))),
    )?;
    Ok(())
}

/// 采集自检：枚举窗口 → 采集其中一帧 → 保存 PNG。
fn self_test() -> Result<(), Box<dyn Error>> {
    use windows_capture::capture::{Context, GraphicsCaptureApiHandler};
    use windows_capture::encoder::ImageFormat;
    use windows_capture::frame::Frame;
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    struct SelfTest {
        path: String,
        saved: bool,
    }

    impl GraphicsCaptureApiHandler for SelfTest {
        type Flags = String;
        type Error = Box<dyn Error + Send + Sync>;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { path: ctx.flags, saved: false })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut Frame,
            capture_control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            if !self.saved {
                out(&format!(
                    "captured frame: {}x{} px, format {:?}\n",
                    frame.width(),
                    frame.height(),
                    frame.color_format()
                ));
                frame.save_as_image(&self.path, ImageFormat::Png)?;
                self.saved = true;
                capture_control.stop();
            }
            Ok(())
        }
    }

    let windows = window_list::list_windows();
    out(&format!("found {} capturable windows:\n", windows.len()));
    for w in &windows {
        out(&format!("  hwnd={:#018x}  {}\n", w.hwnd as u64, w.title));
    }

    let target = windows
        .iter()
        .find(|w| w.title.to_lowercase().contains("notepad"))
        .or_else(|| windows.iter().find(|w| w.title.to_lowercase().contains("chrome")))
        .or_else(|| windows.first());
    let Some(target) = target else {
        out("no window available for capture test\n");
        return Ok(());
    };
    out(&format!("capturing: {}\n", target.title));

    let settings = Settings::new(
        Window::from_raw_hwnd(target.hwnd as *mut std::ffi::c_void),
        CursorCaptureSettings::Default,
        DrawBorderSettings::Default,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Rgba8,
        "selftest_frame.png".to_string(),
    );

    SelfTest::start(settings).map_err(|e| e.to_string())?;
    out("selftest OK, image saved to selftest_frame.png\n");
    Ok(())
}

// ---------------------------------------------------------------------------

/// 拖拽过程中的状态（屏幕坐标）。
struct DragState {
    start: Pos2,
    cur: Pos2,
}

pub struct GenApp {
    windows: Vec<window_list::WinEntry>,
    selected: Option<usize>,
    session: Option<CaptureSession>,
    texture: Option<egui::TextureHandle>,
    frame_size: Option<(u32, u32)>,
    yaml_text: String,
    history: Vec<String>,
    status: String,
    drag: Option<DragState>,
    /// 本帧是否已由拖拽路径处理过（避免与 clicked 重复生成）
    consumed_drag: bool,
    /// 是否需要自动调整窗口尺寸（选中窗口、采集画面尺寸变化时重新武装）
    auto_resize: bool,
    /// 上次自动调整后的窗口尺寸；用户手动调整窗口后置为 None（停止自动调整）
    last_auto_size: Option<Vec2>,
    /// 上次发送自动调整命令的时间（egui 时钟秒），用于宽限期避免误判
    last_resize_at: Option<f64>,
    /// 生成/撤销 YAML 后把编辑区滚动到末尾
    scroll_to_end: bool,
}

impl GenApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        fonts::install_chinese_fonts(&cc.egui_ctx);
        let windows = window_list::list_windows();
        let status = if windows.is_empty() {
            "未找到可采集的窗口".to_owned()
        } else {
            "请在上方选择目标窗口".to_owned()
        };
        Self {
            windows,
            selected: None,
            session: None,
            texture: None,
            frame_size: None,
            yaml_text: String::new(),
            history: Vec::new(),
            status,
            drag: None,
            consumed_drag: false,
            auto_resize: false,
            last_auto_size: None,
            last_resize_at: None,
            scroll_to_end: false,
        }
    }

    // ---------- 采集管理 ----------

    fn stop_capture(&mut self) {
        if let Some(s) = self.session.take() {
            s.stop();
        }
    }

    fn switch_capture(&mut self) {
        self.stop_capture();
        self.texture = None;
        self.frame_size = None;
        // 收到第一帧后自动调整窗口尺寸，让预览区贴合采集画面宽高比
        self.auto_resize = true;
        self.last_auto_size = None;
        let Some(idx) = self.selected else { return };
        let Some(win) = self.windows.get(idx) else { return };
        match CaptureSession::start(win.hwnd) {
            Ok(s) => {
                self.status = format!("正在采集: {}", win.label);
                self.session = Some(s);
            }
            Err(e) => {
                self.status = format!("采集失败: {}", e);
            }
        }
    }

    fn poll_capture(&mut self, ctx: &egui::Context) {
        let Some(session) = &self.session else { return };
        let mut latest: Option<(u32, u32, Vec<u8>)> = None;
        let mut closed = false;
        while let Ok(msg) = session.rx.try_recv() {
            match msg {
                FrameMsg::Frame { w, h, rgba } => latest = Some((w, h, rgba)),
                FrameMsg::Closed => closed = true,
            }
        }
        if closed {
            self.stop_capture();
            self.status = "目标窗口已关闭，采集已停止".into();
        } else if session.is_finished() {
            self.stop_capture();
            self.status = "采集已停止".into();
        } else if let Some((w, h, rgba)) = latest {
            // 采集画面尺寸明显变化时，重新武装自动调整（前提是用户没手动改过窗口大小）
            if let Some((ow, oh)) = self.frame_size {
                if self.last_auto_size.is_some()
                    && ((w as f32 / ow as f32 - 1.0).abs() > 0.05
                        || (h as f32 / oh as f32 - 1.0).abs() > 0.05)
                {
                    self.auto_resize = true;
                }
            }
            self.update_texture(ctx, w, h, &rgba);
            self.frame_size = Some((w, h));
        }
        // 预览需要持续刷新
        ctx.request_repaint();
    }

    fn update_texture(&mut self, ctx: &egui::Context, w: u32, h: u32, rgba: &[u8]) {
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba);
        match &mut self.texture {
            Some(t) => t.set(img, egui::TextureOptions::LINEAR),
            None => {
                self.texture =
                    Some(ctx.load_texture("window_preview", img, egui::TextureOptions::LINEAR));
            }
        }
    }

    // ---------- YAML 生成 ----------

    fn push_yaml(&mut self, item: String) {
        self.history.push(item.clone());
        if !self.yaml_text.is_empty() {
            self.yaml_text.push('\n');
        }
        self.yaml_text.push_str(&item);
        self.scroll_to_end = true;
        self.status = format!("已生成: {}", item);
    }

    fn undo(&mut self) {
        let Some(last) = self.history.pop() else { return };
        let mut lines: Vec<String> = self.yaml_text.lines().map(str::to_owned).collect();
        if let Some(pos) = lines.iter().rposition(|l| l.trim() == last.trim()) {
            lines.remove(pos);
        } else {
            lines.pop();
        }
        self.yaml_text = lines.join("\n");
        self.scroll_to_end = true;
        self.status = "已撤销最后一步".into();
    }

    // ---------- 界面 ----------

    fn toolbar_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("目标窗口:");
                let current = self
                    .selected
                    .and_then(|i| self.windows.get(i))
                    .map(|w| w.label.clone());
                let old = self.selected;
                egui::ComboBox::from_id_salt("window_select")
                    .width(360.0)
                    .selected_text(current.unwrap_or_else(|| "（请选择窗口）".into()))
                    .show_ui(ui, |ui| {
                        for (i, w) in self.windows.iter().enumerate() {
                            ui.selectable_value(&mut self.selected, Some(i), &w.label);
                        }
                    });
                if ui.button("刷新").clicked() {
                    let keep = self
                        .selected
                        .and_then(|i| self.windows.get(i))
                        .map(|w| w.hwnd);
                    self.windows = window_list::list_windows();
                    self.selected =
                        keep.and_then(|hwnd| self.windows.iter().position(|w| w.hwnd == hwnd));
                }
                if self.selected != old {
                    self.switch_capture();
                }
            });
            ui.add_space(4.0);
        });
    }

    fn status_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("statusbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status);
                if let Some((w, h)) = self.frame_size {
                    ui.separator();
                    ui.label(format!("客户区 {}x{} px", w, h));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label("左键点击=tap · 左键拖拽=swipe · 坐标 0~1 相对比例");
                });
            });
        });
    }

    fn config_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("config_panel")
            .resizable(true)
            .default_size(380.0)
            .min_size(240.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.strong("YAML 配置");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("复制").clicked() {
                            ui.ctx().copy_text(self.yaml_text.clone());
                            self.status = "已复制到剪贴板".into();
                        }
                        if ui.button("清空").clicked() {
                            self.yaml_text.clear();
                            self.history.clear();
                            self.status = "已清空".into();
                        }
                        if ui.button("撤销").clicked() {
                            self.undo();
                        }
                    });
                });
                ui.add_space(4.0);

                // 生成新内容后把光标移到末尾，编辑区自动滚动到底
                if self.scroll_to_end {
                    self.scroll_to_end = false;
                    let id = ui.make_persistent_id("yaml_editor");
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                        let end = egui::text::CCursor::new(self.yaml_text.chars().count());
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(end)));
                        egui::TextEdit::store_state(ui.ctx(), id, state);
                        ui.ctx().request_repaint();
                    }
                }

                // 编辑区占满面板剩余高度（内部自行滚动，不留下方空白）
                let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
                let avail_h = ui.available_height();
                let rows = ((avail_h / row_h).floor() as usize).max(2);
                ui.add(
                    egui::TextEdit::multiline(&mut self.yaml_text)
                        .id_salt("yaml_editor")
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(rows),
                );
            });
    }

    fn preview_ui(&mut self, ui: &mut egui::Ui) {
        let (Some(tex), Some((fw, fh))) = (&self.texture, self.frame_size) else {
            ui.centered_and_justified(|ui| {
                ui.label(if self.session.is_some() {
                    "等待画面…"
                } else {
                    "请先在上方选择目标窗口"
                });
            });
            return;
        };
        let fw = fw as f32;
        let fh = fh as f32;

        let avail = ui.available_size();
        if avail.x <= 0.0 || avail.y <= 0.0 {
            return;
        }

        // 自动调整本软件窗口尺寸：让预览区宽高比贴合采集画面，尽量消除留白
        // （只收缩过大的一边，不放大窗口；用户手动调整过后不再自动调整）
        if self.auto_resize {
            self.auto_resize = false;
            if let (Some((fw, fh)), Some(cur)) = (
                self.frame_size,
                ui.ctx().input(|i| i.viewport().inner_rect).map(|r| r.size()),
            ) {
                if fw > 0 && fh > 0 && avail.x > 20.0 && avail.y > 20.0 {
                    let a = fw as f32 / fh as f32;
                    let (ncw, nch) = if avail.x / avail.y > a {
                        (avail.y * a, avail.y)
                    } else {
                        (avail.x, avail.x / a)
                    };
                    let target = Vec2::new(
                        (cur.x + (ncw - avail.x)).max(MIN_WIN_W),
                        (cur.y + (nch - avail.y)).max(MIN_WIN_H),
                    );
                    if (target.x - cur.x).abs() > 1.0 || (target.y - cur.y).abs() > 1.0 {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
                        self.last_auto_size = Some(target);
                        self.last_resize_at = Some(ui.input(|i| i.time));
                    }
                }
            }
        }

        // 保持原始宽高比，居中显示
        let scale = (avail.x / fw).min(avail.y / fh);
        let size = Vec2::new(fw * scale, fh * scale);
        let cursor = ui.cursor();
        let x = cursor.left() + ((avail.x - size.x) / 2.0).max(0.0);
        let y = cursor.top() + ((avail.y - size.y) / 2.0).max(0.0);
        let rect = Rect::from_min_size(Pos2::new(x, y), size);

        // 系统鼠标指针正常显示；采集画面本身不含光标（见 capture.rs 的 WithoutCursor 设置）
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let painter = ui.painter();

        // 画面 + 边框
        painter.rect_filled(rect, 0.0, Color32::from_gray(16));
        painter.image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0, Color32::from_gray(90)), StrokeKind::Outside);

        // 屏幕坐标 → 0~1 相对坐标
        let to_rel = |p: Pos2| -> Vec2 {
            let v = (p - rect.min) / rect.size();
            Vec2::new(v.x.clamp(0.0, 1.0), v.y.clamp(0.0, 1.0))
        };

        // 拖拽：记录起点（按下位置）与当前点
        if response.drag_started() {
            if let Some(p) = response.interact_pointer_pos() {
                let origin = ui.ctx().input(|i| i.pointer.press_origin()).unwrap_or(p);
                self.drag = Some(DragState { start: origin, cur: p });
            }
        }
        if response.dragged() {
            if let Some(d) = self.drag.as_mut() {
                if let Some(p) = response.interact_pointer_pos() {
                    d.cur = p;
                }
            }
        }
        if response.drag_stopped() {
            if let Some(d) = self.drag.take() {
                self.consumed_drag = true;
                let s = to_rel(d.start);
                let e = to_rel(d.cur);
                if d.start.distance(d.cur) >= DRAG_THRESHOLD_PX {
                    self.push_yaml(format!(
                        "- swipe: [[{:.3}, {:.3}], [{:.3}, {:.3}]]",
                        s.x, s.y, e.x, e.y
                    ));
                } else {
                    self.push_yaml(format!("- tap: [{:.3}, {:.3}]", e.x, e.y));
                }
            }
        }
        // 干净点击（没有进入拖拽状态）
        if response.clicked() && !self.consumed_drag && self.drag.is_none() {
            if let Some(p) = response.interact_pointer_pos() {
                let r = to_rel(p);
                self.push_yaml(format!("- tap: [{:.3}, {:.3}]", r.x, r.y));
            }
        }

        // 拖拽中的可视化
        if let Some(d) = &self.drag {
            painter.line_segment([d.start, d.cur], Stroke::new(2.0, Color32::from_rgb(255, 92, 92)));
            painter.circle_filled(d.start, 4.0, Color32::from_rgb(255, 92, 92));
            painter.circle_stroke(d.cur, 4.0, Stroke::new(2.0, Color32::from_rgb(255, 200, 80)));
            let r = to_rel(d.cur);
            painter.text(
                d.cur + Vec2::new(10.0, -18.0),
                Align2::LEFT_BOTTOM,
                format!("({:.3}, {:.3})", r.x, r.y),
                FontId::monospace(12.0),
                Color32::from_rgb(255, 230, 120),
            );
        }
    }
}

impl eframe::App for GenApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // 用户手动调整过窗口尺寸后，停止自动调整，避免互相拉扯
        // （自动调整命令异步生效，留 0.5s 宽限期避免把自身调整误判为用户操作）
        if let Some(last) = self.last_auto_size {
            let t = ui.input(|i| i.time);
            let in_grace = self.last_resize_at.is_some_and(|lt| t - lt < 0.5);
            if !in_grace {
                let cur = ui.ctx().input(|i| i.viewport().inner_rect).map(|r| r.size());
                if let Some(cur) = cur {
                    if (cur.x - last.x).abs() > 8.0 || (cur.y - last.y).abs() > 8.0 {
                        self.last_auto_size = None;
                        self.auto_resize = false;
                    }
                }
            }
        }
        self.poll_capture(ui.ctx());
        self.toolbar_ui(ui);
        self.status_ui(ui);
        self.config_ui(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            self.preview_ui(ui);
        });
        self.consumed_drag = false;
    }
}

impl Drop for GenApp {
    fn drop(&mut self) {
        self.stop_capture();
    }
}
