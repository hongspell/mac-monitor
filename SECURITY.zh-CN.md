<p align="right"><a href="SECURITY.md">English</a> · 简体中文</p>

# 安全策略

## 支持的版本

只有最新的发布版（以及 `main`）会得到修复。

## 报告漏洞

请**不要开公开 issue**。通过 GitHub Security Advisories 私下报告：
**[Report a vulnerability](https://github.com/hongspell/mac-monitor/security/advisories/new)**（仓库 → Security → Advisories → Report a vulnerability）。

请写明受影响的版本、macOS 版本和 Mac 型号、复现步骤和你观察到的影响。一般 7 天内会有首次回复。

## 关注范围

mac-monitor 不联网、不需要特权或隐私权限、只读取系统信息。特别关注：任何让它在设置域和日志目录之外写入、改变系统状态、在 JSON 输出里泄露个人信息（`--probe`、`--dump-once` 会给序列号打码）、或让菜单栏卡死/崩溃的问题。
