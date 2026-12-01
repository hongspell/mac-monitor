//! SMAppService.mainApp（ServiceManagement，公开接口）：把本应用登记为登录项。
//! 只有从 .app 包里运行时才有意义；ad-hoc 签名下可能失败，调用方再改用 LaunchAgent（login.rs）。

use objc2_foundation::NSBundle;
use objc2_service_management::{SMAppService, SMAppServiceStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmStatus {
    NotRegistered,
    Enabled,
    RequiresApproval,
    NotFound,
    Unknown,
}

/// 当前进程是否从 .app 包里运行（有 Bundle ID）。
pub fn in_bundle() -> bool {
    let b = NSBundle::mainBundle();
    b.bundleIdentifier().is_some() && b.bundlePath().to_string().ends_with(".app")
}

pub fn status() -> SmStatus {
    // SAFETY: mainAppService 和 status 没有前置条件。
    let st = unsafe { SMAppService::mainAppService().status() };
    match st {
        SMAppServiceStatus::NotRegistered => SmStatus::NotRegistered,
        SMAppServiceStatus::Enabled => SmStatus::Enabled,
        SMAppServiceStatus::RequiresApproval => SmStatus::RequiresApproval,
        SMAppServiceStatus::NotFound => SmStatus::NotFound,
        _ => SmStatus::Unknown,
    }
}

pub fn register() -> Result<(), String> {
    // SAFETY: 同上；错误以 NSError 返回。
    unsafe { SMAppService::mainAppService().registerAndReturnError() }
        .map_err(|e| format!("SMAppService register：{}", e.localizedDescription()))
}

pub fn unregister() -> Result<(), String> {
    // SAFETY: 同上。
    unsafe { SMAppService::mainAppService().unregisterAndReturnError() }
        .map_err(|e| format!("SMAppService unregister：{}", e.localizedDescription()))
}
