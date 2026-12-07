# 更新日志 / Changelog

本文件记录 vx-m-open 的所有重要变更。

格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循 [语义化版本](https://semver.org/lang/zh-CN/)。

## [1.5.0] - 2026-12-07

### Added
- 远程兼容清单升级 Schema v2 + minisign 签名：应用端验签后才采信，篡改清单被拒
- 后端强制门控：清单标记 broken 时拒绝新建副本/启动新实例（已运行实例不受影响），disabled 时拒绝全部管理操作；前端绕不过去
- 清单状态落盘缓存：拉取/验签失败自动回退最近一次成功数据（超过 7 天在设置页提示），不再“离线 = 假装全正常”
- 设置页新增「兼容状态」来源提示（已同步 / 缓存时间 / 尚未同步）
- 更新横幅改为主题色实色 + 白字，下载进度与百分比内联横幅展示

### Changed
- 启用 updater `requireSignedVersion`：拒绝不带版本号的旧式签名，防“新版号 + 旧签名”降级攻击（历史签名审计确认 v1.1.0+ 全部携带版本，无破坏性）
- 「立即更新」前校验更新通道版本与横幅提示版本一致，不一致拒装并降级「前往官网」
- 前端不再自行拉取兼容清单，统一走后端验签通道

---

## [1.4.1] - 2026-12-02

### Added
- Windows 实例槽位持久化（配置 Schema v3）：微信退出、工具重启或升级后，实例条目与自定义命名保留，可一键重新启动并自动重新绑定进程
- 旧版实例备注自动迁移为同名槽位，不丢用户命名；未关联的运行实例可“关联为实例”

### Changed
- Windows 实例列表改为“已保存实例”视角：运行中 / 已关闭 / 未关联三态，关闭的实例仍显示并可启动
- 实例名称改为持久化槽位命名，不再随进程关闭失效

### Fixed
- 升级首启迁移只保留仍存活的实例备注转槽位，死进程的历史残留备注不再以“已关闭”槽位形式出现

## [1.4.0] - 2026-12-01

### Security
- 外部链接打开改为严格 URL 解析 + 主机白名单（官网与项目主页），Windows 改用 `ShellExecuteW`，移除 `cmd /C start` 的 shell 解析路径
- 配置解析失败时隔离损坏文件为 `aliases.json.corrupt-<时间戳>` 并返回可读错误，不再静默用默认值覆盖

### Added
- 配置 Schema v2：`schemaVersion` + `profiles.wechat` 分区，旧版平铺配置自动迁移；读改写进程内互斥、唯一临时文件、fsync 后原子替换
- macOS 副本所有权标记（`Contents/vxmo-owner.json`），无标记目录不再被自动删除
- macOS 改名事务化：预检前移，journal + Info.plist 备份，失败逆序回滚
- macOS 重建 journal 与启动恢复：中断后 `.vxmo-old` 自动恢复原位；创建 / 改名 / 删除 / 重建串行化

### Fixed
- Windows 路径比较折叠重复分隔符（如 `D:\\Weixin\\Weixin.exe`），修复启动实例误报超时与运行实例不显示
- 设置页「前往下载」仅在一键更新不可用或失败后显示，与顶部横幅一致

### Changed
- Windows 启动成功判定收紧：仅「互斥体已解除」或「15 秒内出现可见窗口」算成功，进程存活不再单独算成功；互斥体查询错误不再被掩盖

### CI
- 新增 PR/main CI：Rust fmt、clippy、单测（macOS + Windows）+ 前端 typecheck、lint、构建
- 新增 `scripts/check-version.mjs`：校验 tag 与四处版本号一致
- 发布改为草稿→统一公开：双平台产物齐全才发布正式 Release

### Docs
- 删除 README 中绕过微信 4 账号限制的建议，补充 Windows 未签名安装提示与零遥测说明

---

## [1.3.1] - 2026-11-30

### Security
- 后端校验应用路径、macOS 副本 Bundle ID 与符号链接逃逸，管理操作仅作用于受管理目录中的应用
- 激活与关闭流程绑定 PID、进程启动时间和可执行路径，防止进程身份误判与 PID 复用风险
- Windows 启动、关闭与子进程收割使用经过验证的进程身份和句柄，避免误操作其他进程

### Fixed
- 修复 macOS 系统路径规范化后副本运行状态可能无法匹配的问题
- Windows 启动恢复线程失败时返回明确错误并清理新创建的进程

---

## [1.3.0] - 2026-11-23

### Added
- **远程兼容清单**：客户端定期从官网拉取 `profiles/manifest.json`，微信多开机制出问题时无需发版即可远程降级
- 三档远程状态：`degraded`（警示横幅 + 功能可用）/ `broken`（暂停新建实例，已有实例不受影响）/ `disabled`（隐藏操作入口，运行中的实例仍可激活和关闭）
- `minAppVersion` 支持：旧客户端自动跳过不兼容的清单条目
- 离线与弱网兜底：拉取失败静默回退内置状态，断网行为与 v1.2 完全一致，全程零打扰
- 补充 `LICENSE`（MIT），`package.json` / `Cargo.toml` 增加 license 与 repository 字段
- 新增 `SECURITY.md` 安全政策与 `CONTRIBUTING.md` 贡献指南

### Changed
- 设置页版本行在满足一键更新条件时提供「立即更新」按钮，「前往下载」降级为兜底（与更新横幅行为对齐）

---

## [1.2.0] - 2026-11-04

- 🏗️ 多开引擎抽象重构：macOS 副本模型 / Windows 互斥体模型统一到引擎层，为后续扩展铺路
- 🔄 「全部重建」事务化：逐目标执行、单项失败不再中断整批，其余副本照常重建
- 🔒 移除匿名安装统计，下载量以 GitHub Release 计数为准，保持零遥测
- 📖 说明微信 4.1.7+ 同一设备同时登录上限 4 个账号为官方限制

---

## [1.1.0] - 2026-10-26

### Added
- **应用内自动更新**：接入 Tauri updater 插件，更新包经 minisign 签名校验
- **一键更新**：更新横幅可直接下载安装并重启，失败自动降级为官网下载
- **双通道更新源**：官网 `vxmo.cting.vip` 优先，GitHub Release 兜底
- **Windows 安装器双语**：NSIS 跟随系统语言（中/英），MSI 提供 zh-CN / en-US 两个语言包

### Changed
- 更新检测改为优先读取官网发布信息，国内网络下更快更稳，不受 GitHub API 限流影响
- CI 发布流程自动注入更新签名私钥并生成 `latest.json`

### Removed
- **取消匿名安装统计**：曾短暂加入的匿名统计已完全移除，下载量以 GitHub Release 计数为准，项目保持**零遥测**承诺

---

## [1.0.2] - 2026-10-22

### Added
- Windows 实例支持临时备注（跟随进程生命周期）；启动新实例时可先填备注再启动
- 设置页重组为「通用 / 环境 / 关于 / 支持作者」四组，版本与检查更新合并为一行
- 「支持作者」捐赠入口（微信 / 支付宝收款码）

### Fixed
- **安全性**：设置 CSP 白名单；`aliases.json` 改为原子写入；rename 失败时清理临时文件
- **进程安全**：收割残留子进程前校验 exe 名，防止 PID 复用误杀无关进程
- Windows 关闭实例时清理残留帮手子进程
- 运行实例检测改用进程映像名匹配，修复漏检问题
- 进程刷新显式指定 exe/cmd 字段，修复 Windows 子进程过滤失效
- 更新检查增加 5s 超时；超时覆盖响应体读取，异常响应不再误判为「已是最新」
- 互斥体候选名放宽以覆盖微信 4.x，启动超时按进程存活判定成败并保留失败原因
- 弹框点击空白不再关闭，改为 Esc 关闭防误触

### Performance
- `sysinfo` 改为最小化进程刷新，降低 3 秒轮询开销
- 窗口不可见时暂停轮询

---

## [1.0.1] - 2026-10-22

### Added
- 设置页新增「官网」入口，直达 vxmo.cting.vip 下载最新安装包
- 侧边栏底部新增 GitHub 入口按钮

### Changed
- 版本检查改为优先读取官网发布信息，国内网络下响应更快

---

## [1.0.0] - 2026-10-21

首个正式版本。

### Added
- **macOS 副本模型**：APFS 克隆 + 改 Bundle ID + ad-hoc 重签名，约 10 秒生成独立副本；自定义名称同步显示在 Finder / 启动台 / Dock
- **Windows 本体多开**：挂起启动 + 关闭单实例互斥体，不产生副本文件，支持微信 3.x（`WeChat.exe`）与 4.x（`Weixin.exe`）
- **环境检测**：macOS 扫描应用目录、Windows 读注册表，自动识别微信安装路径与版本
- **实例面板**：实时显示运行状态、PID、启动时间；启动 / 激活 / 关闭一处完成
- **版本同步**：微信升级后提示重建副本，账号数据保留、无需重新登录
- **中英双语界面**，跟随系统语言，可手动切换
- **明暗主题**：亮色 / 暗色 / 跟随系统
- **锁定设计系统** `design.md`：平台母语式界面语言（macOS 系统设置风格 / Windows Fluent 风格）

---

## 版本兼容说明

| 微信版本 | macOS | Windows |
| --- | --- | --- |
| macOS 微信 4.x | ✅ 已在 4.2.0.12 实测 | — |
| Windows 微信 3.x（`WeChat.exe`） | — | ✅ 支持 |
| Windows 微信 4.x（`Weixin.exe`） | — | ✅ 支持 |

> ⚠️ 微信 4.1.7+ 起，同一设备同时登录上限为 **4 个账号**，第 5 个会提示「暂无法在当前设备登录更多账号」。此为**微信官方限制**，非本工具问题。
>
> ⚠️ 微信版本更新可能使多开机制失效，本工具会尽力跟进适配，但不作任何保证。详见 [DISCLAIMER.md](DISCLAIMER.md)。

[未发布 / Unreleased]: https://github.com/xiaoRui278/vx-m-open/compare/v1.3.1...HEAD
[1.3.1]: https://github.com/xiaoRui278/vx-m-open/compare/v1.3.0...v1.3.1
[1.3.0]: https://github.com/xiaoRui278/vx-m-open/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/xiaoRui278/vx-m-open/compare/v1.1.0...v1.2.0
[1.1.0]: https://github.com/xiaoRui278/vx-m-open/compare/v1.0.2...v1.1.0
[1.0.2]: https://github.com/xiaoRui278/vx-m-open/compare/v1.0.1...v1.0.2
[1.0.1]: https://github.com/xiaoRui278/vx-m-open/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/xiaoRui278/vx-m-open/releases/tag/v1.0.0
