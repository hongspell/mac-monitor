//! 所有直接调用系统 C 接口的代码都集中在这里（以及将来的 `ui` 模块）。
//! 对外只暴露安全的封装；系统对象一律用 RAII 释放。

pub mod cf;
pub mod hid;
pub mod login;
pub mod iokit;
pub mod power;
pub mod session;
pub mod smc;
pub mod sysctl;
pub mod dispatch;
pub mod mach;
pub mod volume;
