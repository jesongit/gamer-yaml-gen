# gamer-yaml-gen

[![build-release](https://github.com/jesongit/gamer-yaml-gen/actions/workflows/release.yml/badge.svg)](https://github.com/jesongit/gamer-yaml-gen/actions/workflows/release.yml)

窗口操作 YAML 配置生成器：通过 **Windows Graphics Capture** 实时预览目标窗口，
在预览区点击 / 拖拽，自动生成相对坐标的 YAML 操作配置（`tap` / `swipe`）。

## 下载

每次 push 到 `main` 后，GitHub Actions 自动构建并 UPX 压缩，发布到
[Releases](https://github.com/jesongit/gamer-yaml-gen/releases)（tag: `continuous`，
仅包含压缩后的 exe，单文件免安装）。

## 本地构建

```
cargo build --release          # 或直接跑 pack.ps1 一步出 zip
powershell -ExecutionPolicy Bypass -File pack.ps1
```

## 用法

- **顶部**：选择目标窗口（下拉框），可点「刷新」重新枚举窗口列表
- **左下**：窗口实时预览（保持原始宽高比、居中显示；采集画面不含鼠标光标，你自己的鼠标指针正常显示）
  - 鼠标左键**点击** → 生成 `- tap: [x, y]`
  - 鼠标左键**拖拽** → 生成 `- swipe: [[x1, y1], [x2, y2]]`
  - 坐标均为 **0~1 相对比例**（相对窗口**客户区**画面，已自动去掉标题栏和边框），保留 3 位小数
  - 拖拽距离小于 5px 视为点击
  - 选中窗口后自动调整软件窗口尺寸，让预览区贴合采集画面宽高比、尽量不留黑边；
    手动调整过窗口大小后即停止自动调整
- **右下**：YAML 配置区（编辑区占满整个面板）
  - 可手动编辑文本
  - 「撤销」撤销最后一步生成、「清空」清空全部、「复制」复制到剪贴板
  - 生成/撤销后自动滚动到底部

## 调试命令

```
cargo run -- --list-windows   # 仅列出当前可采集的窗口
cargo run -- --selftest       # 采集一个窗口的一帧并保存为 selftest_frame.png
```

无控制台环境下（直接双击 exe），诊断输出写入 `gamer-yaml-gen.log`。

## 说明与限制

- 只能采集**可见且未最小化**的顶层窗口；最小化后采集会自动停止
- 部分全屏独占（exclusive fullscreen）游戏、受 DRM 保护的画面无法被
  Windows Graphics Capture 采集，请使用无边框窗口模式
- 目标窗口被关闭时，采集会自动停止
- WGC 采集到的是包含标题栏在内的整个窗口，本工具会**自动裁剪掉标题栏和
  边框**，只保留客户区画面；坐标始终相对客户区（0~1），与窗口缩放无关
