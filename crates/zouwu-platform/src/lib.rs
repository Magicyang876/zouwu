//! zouwu-platform —— 平台能力层。
//!
//! v1 只实现 Windows（见 ADR-001），但所有平台相关逻辑
//! 都必须待在本 crate 里，UI 与领域层通过这里的函数/ trait 使用。

/// 把面板窗口抬到最前（仅 KDE）：Wayland 没有 raise 接口，靠 KWin 脚本代劳。
#[cfg(target_os = "linux")]
#[path = "activate_linux.rs"]
pub mod activate;
pub mod assets;
#[cfg(target_os = "windows")]
pub mod autostart;
/// 开机自启：Windows 写 `HKCU\...\Run`，Linux 写 XDG autostart 的 `.desktop`。
#[cfg(not(target_os = "windows"))]
#[path = "autostart_linux.rs"]
pub mod autostart;
#[cfg(target_os = "windows")]
pub mod clipboard;
/// 剪贴板：Windows 读剪贴板序号，Linux 走 wl_data_device（惰性读 + 缓存）。
#[cfg(not(target_os = "windows"))]
#[path = "clipboard_linux.rs"]
pub mod clipboard;
/// 控制台：GUI 子系统的 exe 怎么才能「恰好」在终端里打印。
#[cfg(target_os = "windows")]
pub mod console;
#[cfg(not(target_os = "windows"))]
#[path = "console_stub.rs"]
pub mod console;
/// 字体文件的 `name` 表解析（纯 Rust，可测）。
pub mod fontfile;
pub mod fontpack;
/// 全局热键：注册器（槽位/回退逻辑）与平台无关，只有后端换。
/// Windows 走 `RegisterHotKey`；Linux 走 global-hotkey 的 X11 后端
/// （在 KWin Wayland 会话里就是 XWayland，KWin 会把 X11 客户端的
/// `XGrabKey` 当全局快捷键处理）。
#[cfg(not(target_os = "linux"))]
pub mod hotkey;
#[cfg(target_os = "linux")]
#[path = "hotkey_linux.rs"]
pub mod hotkey;
/// Linux 的全局热键：走 KDE 的 `kglobalaccel`（Wayland 下唯一不打扰用户的路径）。
///
/// 纯 X11 会话或非 KDE 桌面上仍然需要 `XGrabKey`，所以旧的实现留着当后端，
/// 也顺便提供 `Slot` 的定义。
#[cfg(target_os = "linux")]
#[path = "hotkey.rs"]
pub(crate) mod hotkey_x11;

#[cfg(target_os = "windows")]
pub mod install;
/// 安装/卸载：Windows 走 Program Files + 注册表，Linux 走 XDG 目录。
#[cfg(not(target_os = "windows"))]
#[path = "install_linux.rs"]
pub mod install;
/// 分层窗口：Windows 走 `UpdateLayeredWindow`，Linux 走 `zwlr_layer_shell_v1` + `wl_shm`。
#[cfg(target_os = "windows")]
pub mod layer;
#[cfg(not(target_os = "windows"))]
#[path = "layer_linux.rs"]
pub mod layer;
pub mod logging;
#[cfg(target_os = "windows")]
pub(crate) mod reg;
/// 终止信号：让 `SIGTERM` 也走正常退出（退出时要还原 KDE 的拖动修饰键等）。
#[cfg(target_os = "linux")]
#[path = "signal_linux.rs"]
pub mod signal;
#[cfg(target_os = "windows")]
pub mod single_instance;
/// 单实例：Windows 用命名内核事件，Linux 用 flock + unix socket。
#[cfg(not(target_os = "windows"))]
#[path = "single_instance_linux.rs"]
pub mod single_instance;

/// 系统字体：改 Windows 自己的界面字体（读/写 `NONCLIENTMETRICS`、拍快照、导 `.reg`）。
pub mod sysfont;
/// 文本栅格化：Windows 走 GDI，Linux 走 fontconfig + FreeType（都是系统共享字体，
/// 常驻内存≈0）；其余平台留占位。
#[cfg(target_os = "windows")]
pub mod text_gdi;
#[cfg(target_os = "linux")]
#[path = "text_gdi_linux.rs"]
pub mod text_gdi;
#[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
#[path = "text_gdi_stub.rs"]
pub mod text_gdi;
#[cfg(target_os = "windows")]
pub mod tray;
/// 系统托盘：Windows 走通知区域，Linux 走 StatusNotifierItem（D-Bus，KDE 原生）。
#[cfg(not(target_os = "windows"))]
#[path = "tray_linux.rs"]
pub mod tray;

/// Alt 拖动窗口（AltSnap 的最小集：拖动 / 双击最大化 / 滚轮最大化与还原）。
#[cfg(target_os = "windows")]
pub mod altdrag;
/// Linux：不自己实现钩子，改为把 KWin 的"按住 Alt 拖动"打开（见模块文档）。
#[cfg(target_os = "linux")]
#[path = "altdrag_linux.rs"]
pub mod altdrag;
#[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
#[path = "altdrag_stub.rs"]
pub mod altdrag;
/// 跑一条用户写的命令 / 打开一个程序（自定义气泡球的执行端）。
pub mod bitwarden;
pub mod dialogs;
/// 护眼遮罩（蓝光过滤）：一层点击穿透的暖色窗口。
#[cfg(target_os = "windows")]
pub mod eyecare;
/// Linux：每块屏一个 layer-shell 的 overlay 表面（合成器保证层序，不需要 hook）。
#[cfg(target_os = "linux")]
#[path = "eyecare_linux.rs"]
pub mod eyecare;
#[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
#[path = "eyecare_stub.rs"]
pub mod eyecare;
pub mod launch;
/// 本机已安装的程序（启动器的数据源）。
pub mod programs;
pub mod reload;
#[cfg(target_os = "windows")]
pub mod screen;
#[cfg(not(target_os = "windows"))]
#[path = "screen_stub.rs"]
pub mod screen;
#[cfg(target_os = "windows")]
mod selection_copy_windows;
#[cfg(target_os = "windows")]
pub mod selection_windows;
pub mod skinpack;
pub mod translation;
#[cfg(target_os = "windows")]
pub mod translation_window;

use std::fs;
use std::path::{Path, PathBuf};

use zouwu_core::config::{Config, WindowState};

/// 打开配置目录（"配置文件…"入口）。
pub fn open_config_dir() -> bool {
    open_dir(&config_dir())
}

/// 用系统文件管理器打开一个目录。
///
/// 故意用 `explorer` 而不是 `ShellExecuteW`：前者对"路径里有空格/中文"的
/// 处理是系统自己做的，而且不需要我们再声明一堆 COM 相关的东西。
pub fn open_dir(dir: &Path) -> bool {
    let _ = fs::create_dir_all(dir);
    #[cfg(target_os = "windows")]
    {
        match std::process::Command::new("explorer").arg(dir).spawn() {
            Ok(_) => true,
            Err(err) => {
                log::warn!("explorer failed for {}: {err}", dir.display());
                false
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        matches!(std::process::Command::new("open").arg(dir).spawn(), Ok(_))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        matches!(
            std::process::Command::new("xdg-open").arg(dir).spawn(),
            Ok(_)
        )
    }
}

/// 配置根目录：Windows `%APPDATA%\zouwu`，其它平台 `$XDG_CONFIG_HOME/zouwu`。
pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("zouwu");
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("zouwu");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config").join("zouwu");
    }
    PathBuf::from(".zouwu")
}

fn read_to_string(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

/// 原子写：先写临时文件再 rename，避免半个文件。
fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, contents)?;
    fs::rename(&tmp, path)
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn state_path() -> PathBuf {
    config_dir().join("state.toml")
}

pub fn history_path() -> PathBuf {
    config_dir().join("history.toml")
}

/// 读剪贴板历史。文件不存在就是空历史（第一次启动的常态）。
pub fn load_history() -> zouwu_core::history::History {
    match read_to_string(&history_path()) {
        Some(text) => zouwu_core::history::History::from_toml(&text),
        None => zouwu_core::history::History::new(zouwu_core::history::DEFAULT_LIMIT),
    }
}

pub fn save_history(history: &zouwu_core::history::History) {
    // 写失败只记日志：历史丢了是小事，让复制这个动作本身失败才是大事。
    if let Err(err) = write_atomic(&history_path(), &history.to_toml()) {
        log::warn!("failed to save clipboard history: {err}");
    }
}

/// 读取配置；文件不存在或解析失败时写回默认配置并返回默认值。
pub fn load_config() -> Config {
    let path = config_path();
    match read_to_string(&path) {
        Some(text) => match Config::from_toml(&text) {
            Ok(cfg) => cfg.migrated(),
            Err(err) => {
                log::warn!("config parse failed ({err}); backing up and using defaults");
                let _ = fs::rename(&path, path.with_extension("bad.toml"));
                let cfg = Config::default();
                let _ = write_atomic(&path, &cfg.to_toml());
                cfg
            }
        },
        None => {
            let cfg = Config::default();
            if let Err(err) = write_atomic(&path, &cfg.to_toml()) {
                log::warn!("failed to write default config: {err}");
            }
            cfg
        }
    }
}

pub fn save_config(cfg: &Config) {
    if let Err(err) = write_atomic(&config_path(), &cfg.to_toml()) {
        log::warn!("failed to save config: {err}");
    }
}

pub fn load_window_state() -> Option<WindowState> {
    let text = read_to_string(&state_path())?;
    toml::from_str::<WindowState>(&text).ok()
}

pub fn save_window_state(state: WindowState) {
    let text = toml::to_string(&state).unwrap_or_default();
    if let Err(err) = write_atomic(&state_path(), &text) {
        log::warn!("failed to save window state: {err}");
    }
}

/// 当前平台名，写进日志便于排查。
pub fn platform_name() -> &'static str {
    #[cfg(windows)]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "linux"
    }
    #[cfg(not(any(windows, unix)))]
    {
        "unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_dir_is_not_empty() {
        assert!(!config_dir().as_os_str().is_empty());
    }

    #[test]
    fn atomic_roundtrip() {
        let dir = std::env::temp_dir().join("zouwu-test-atomic");
        let path = dir.join("x.toml");
        write_atomic(&path, "a = 1\n").unwrap();
        assert_eq!(read_to_string(&path).as_deref(), Some("a = 1\n"));
        let _ = fs::remove_dir_all(&dir);
    }
}
