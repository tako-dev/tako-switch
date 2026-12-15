//! Windows 后台子进程的无控制台封装。
//!
//! GUI 进程（`windows_subsystem = "windows"`）用 `std::process::Command` /
//! `tokio::process::Command` 拉起控制台程序（`powershell.exe`、`cmd.exe`、
//! `tasklist.exe`、`node.exe`、`.cmd`/`.bat` 包装器等）时，如果没有
//! `CREATE_NO_WINDOW`（`0x08000000`），Windows 会为该子进程分配一个新的可见
//! 控制台，用户看到的就是一闪而过的黑色终端窗口。扫描配置、覆盖配置、重启
//! agent、安装 CLI 都会走这些路径。
//!
//! 交互式「打开终端」功能必须保持可见，调用方用 `allow_visible_console` 显式豁免，
//! 并由 `no_console_window_guard` 源码门禁核对白名单。

/// `CREATE_NO_WINDOW`：不为子进程分配可见控制台。
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `DETACHED_PROCESS`：GUI 子进程不继承父进程控制台（发布版父进程本来就没有）。
pub const DETACHED_PROCESS: u32 = 0x0000_0008;

/// `CREATE_NEW_PROCESS_GROUP`：与 `DETACHED_PROCESS` 组合，让重启后的 GUI
/// 在本进程退出（更新重启）后继续独立存活。
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// 给 `std::process::Command` 打上 `CREATE_NO_WINDOW` 后交还，方便链式调用。
/// 非 Windows 原样返回。
///
/// 调用点必须先把命令绑成 `let mut cmd = Command::new(...); cmd.args(...);`，
/// 再传 `cmd`。不要写 `quiet(Command::new(x).args(...))`：Windows 上 `.args()`
/// 返回 `&mut Command`，Unix 上返回 `Command`。
pub fn quiet(mut cmd: std::process::Command) -> std::process::Command {
    hide_console(&mut cmd);
    cmd
}

/// 给已有的 `std::process::Command` 原地打上 `CREATE_NO_WINDOW`。非 Windows 为空操作。
pub fn hide_console(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// 给 `tokio::process::Command` 打上 `CREATE_NO_WINDOW` 后交还。非 Windows 原样返回。
pub fn quiet_tokio(mut cmd: tokio::process::Command) -> tokio::process::Command {
    hide_console_tokio(&mut cmd);
    cmd
}

/// 给已有的 `tokio::process::Command` 原地打上 `CREATE_NO_WINDOW`。非 Windows 为空操作。
pub fn hide_console_tokio(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// 启动一个应保持可见的交互式控制台（「在终端中打开」）。
///
/// 这是 `no_console_window_guard` 允许裸 `Command::new` 的唯一豁免标记：
/// 调用本身不改创建标志，只让源码门禁能定位到刻意保留可见窗口的位置。
pub fn allow_visible_console(cmd: std::process::Command) -> std::process::Command {
    cmd
}
