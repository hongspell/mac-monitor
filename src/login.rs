//! 登录时启动：先用 SMAppService.mainApp；失败（或不在 .app 里运行）时改用
//! ~/Library/LaunchAgents/local.macmonitor.plist（RunAtLoad，不设 KeepAlive）。见 D-032。

use std::path::PathBuf;

use crate::ffi::login::{self as sm, SmStatus};

pub const AGENT_LABEL: &str = "local.macmonitor";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    SmAppService,
    /// 已登记，但要用户在“系统设置 > 通用 > 登录项”里允许。
    SmAppServicePending,
    LaunchAgent,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// LaunchAgent 的 plist 内容（纯函数）。
pub fn agent_plist(exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{AGENT_LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
</dict>
</plist>
"#,
        xml_escape(exe)
    )
}

pub fn agent_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library/LaunchAgents")
            .join(format!("{AGENT_LABEL}.plist")),
    )
}

/// 当前是否已设为登录时启动，用的哪种方式。
pub fn current() -> Option<Method> {
    if sm::in_bundle() {
        match sm::status() {
            SmStatus::Enabled => return Some(Method::SmAppService),
            SmStatus::RequiresApproval => return Some(Method::SmAppServicePending),
            _ => {}
        }
    }
    agent_path()
        .filter(|p| p.exists())
        .map(|_| Method::LaunchAgent)
}

pub fn enable() -> Result<Method, String> {
    if sm::in_bundle() {
        match sm::register() {
            Ok(()) => match sm::status() {
                SmStatus::Enabled => return Ok(Method::SmAppService),
                SmStatus::RequiresApproval => return Ok(Method::SmAppServicePending),
                other => crate::log::error(
                    "login-sm",
                    &format!("登记后状态 {other:?}，改用 LaunchAgent"),
                ),
            },
            Err(e) => crate::log::error("login-sm", &format!("{e}，改用 LaunchAgent")),
        }
    }
    let exe = std::env::current_exe().map_err(|e| format!("取不到可执行文件路径：{e}"))?;
    let path = agent_path().ok_or("取不到 HOME")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, agent_plist(&exe.to_string_lossy()))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Method::LaunchAgent)
}

pub fn disable() -> Result<(), String> {
    let mut errs = Vec::new();
    if sm::in_bundle()
        && matches!(sm::status(), SmStatus::Enabled | SmStatus::RequiresApproval)
        && let Err(e) = sm::unregister()
    {
        errs.push(e);
    }
    if let Some(p) = agent_path().filter(|p| p.exists())
        && let Err(e) = std::fs::remove_file(&p)
    {
        errs.push(format!("{}: {e}", p.display()));
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_has_label_path_and_run_at_load_without_keepalive() {
        let p = agent_plist("/Users/a b/Applications/MacMonitor.app/Contents/MacOS/mac-monitor");
        assert!(p.contains("<string>local.macmonitor</string>"));
        assert!(p.contains(
            "<string>/Users/a b/Applications/MacMonitor.app/Contents/MacOS/mac-monitor</string>"
        ));
        assert!(p.contains("<key>RunAtLoad</key>\n\t<true/>"));
        assert!(!p.contains("KeepAlive"));
        assert!(agent_plist("/x&<y>").contains("/x&amp;&lt;y&gt;"));
    }
}
