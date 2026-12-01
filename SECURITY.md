<p align="right">English · <a href="SECURITY.zh-CN.md">简体中文</a></p>

# Security policy

## Supported versions

Only the latest release (and `main`) receives fixes.

## Reporting a vulnerability

Please **do not open a public issue**. Report privately through GitHub Security Advisories:
**[Report a vulnerability](https://github.com/hongspell/mac-monitor/security/advisories/new)** (repository → *Security* → *Advisories* → *Report a vulnerability*).

Include the affected version, macOS version and Mac model, steps to reproduce, and the impact you see. You should get a first response within 7 days.

## Scope notes

mac-monitor has no network access, runs without privileges or privacy permissions, and only reads system information. Of particular interest: anything that makes it write outside its settings domain and log directory, change system state, leak personal data in its JSON output (`--probe`, `--dump-once` redact serial numbers), or crash/hang the menu bar.
