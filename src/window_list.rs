//! 顶层窗口枚举：筛选出可以被 WGC 采集的窗口。

use std::collections::HashMap;
use std::ffi::c_void;

use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;

/// 一个可采集的窗口。
pub struct WinEntry {
    /// 窗口句柄（HWND）。
    pub hwnd: isize,
    /// 窗口标题。
    pub title: String,
    /// 下拉框中显示的文本（重名时带序号后缀）。
    pub label: String,
}

/// 枚举可采集的顶层窗口：
/// 可见、有标题、非最小化、非工具窗口、非本进程、尺寸不小于 8x8。
pub fn list_windows() -> Vec<WinEntry> {
    let self_pid = unsafe { GetCurrentProcessId() };
    let mut entries: Vec<WinEntry> = Vec::new();

    // windows-capture 的 enumerate 已过滤掉不可见 / 工具窗口 / 子窗口
    if let Ok(windows) = windows_capture::window::Window::enumerate() {
        for w in windows {
            let hwnd = w.as_raw_hwnd() as isize;
            let title = w.title().unwrap_or_default();
            let title = title.trim().to_string();
            if title.is_empty() {
                continue;
            }
            // 最小化的窗口无法用 WGC 采集
            if unsafe { IsIconic(hwnd as *mut c_void) } != 0 {
                continue;
            }
            // 排除本工具自身的窗口
            if w.process_id().ok() == Some(self_pid) {
                continue;
            }
            // 排除过小的窗口
            if let Ok(r) = w.rect() {
                if r.right - r.left < 8 || r.bottom - r.top < 8 {
                    continue;
                }
            }
            entries.push(WinEntry { hwnd, title, label: String::new() });
        }
    }

    // 按标题排序（不区分大小写），重名时加序号后缀
    entries.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    let mut seen: HashMap<String, u32> = HashMap::new();
    for e in &mut entries {
        let n = seen.entry(e.title.clone()).or_insert(0);
        *n += 1;
        e.label = if *n == 1 { e.title.clone() } else { format!("{} ({})", e.title, n) };
    }
    entries
}
