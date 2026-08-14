//! 加载系统中文字体，保证界面中文正常显示（egui 默认字体不含 CJK 字形）。

use std::sync::Arc;

/// 依次尝试常见系统中文字体，找到第一个就启用。
pub fn install_chinese_fonts(ctx: &egui::Context) {
    const CANDIDATES: [&str; 4] = [
        "C:\\Windows\\Fonts\\msyh.ttc",   // 微软雅黑
        "C:\\Windows\\Fonts\\simhei.ttf", // 黑体
        "C:\\Windows\\Fonts\\simsun.ttc", // 宋体
        "C:\\Windows\\Fonts\\Deng.ttf",   // 等线
    ];

    for path in CANDIDATES {
        let Ok(bytes) = std::fs::read(path) else { continue };
        let mut fonts = egui::FontDefinitions::default();
        let name = "zh-cn".to_owned();
        fonts
            .font_data
            .insert(name.clone(), Arc::new(egui::FontData::from_owned(bytes)));
        // 比例字体（界面文字）优先使用中文字体；
        // 等宽字体（YAML 编辑器）作为回退，避免 CJK 显示为方块。
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            list.insert(0, name.clone());
        }
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            list.push(name);
        }
        ctx.set_fonts(fonts);
        return;
    }
}
