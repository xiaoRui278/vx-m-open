# Windows 一键更新走查记录

- 日期：2026-12-01
- 对象：Windows 已安装 v1.3.0，应用内「立即更新」升级到 v1.3.1
- 结果：✅ 成功下载、安装并重启，版本更新为 v1.3.1

## 修复前的故障

- 现象：点击「立即更新」报错
  `error sending request for url (https://github.com/xiaoRui278/vx-m-open/releases/latest/download/latest.json)`
- 根因：官网 `latest.json` 的 `notes` 字段是 JSON 数组，而 Tauri updater 2.14 的
  `RemoteRelease.notes` 是 `Option<String>` → 官网清单反序列化失败 → 插件继续尝试
  GitHub 兜底 → GitHub 在国内不可达 → 最终只暴露 GitHub 的请求错误。
- macOS 此前更新成功，是因为 GitHub 兜底可达，掩盖了官网清单不可用的问题。

## 修复

1. 官网仓库 `scripts/gen-latest.sh`：`latest.json` 的 `notes` 输出单个字符串（`\n` 连接），
   `latest.js` 仍保持数组供页面展示。
2. 重新生成并上传 `latest.json` 到 OSS，线上校验：
   - `notes` 为字符串
   - `platforms` 含 `windows-x86_64`，URL 指向官网安装包
   - `Access-Control-Allow-Origin: *`、`Cache-Control: no-cache`
3. 官网仓库提交 `919c031`；应用仓库修复设置页按钮互斥（`cc52ad0`，随 v1.4 生效）。

## 新发现：启动实例误报失败、实例列表不显示（v1.3.1）

- 现象：Windows v1.3.1 + 微信 4.2.0.53，点击「启动新实例」后微信窗口实际已打开，
  但界面显示「尚未运行任何实例」，并报错
  「启动超时：未能解除微信单实例限制（未在进程中发现任何互斥体）」
- 分析：检测路径显示为 `D:\\Weixin\\Weixin.exe`（重复分隔符）。v1.3.1 的
  `normalized_path` 只做 `/`→`\` 和转小写，不折叠重复分隔符；而进程 exe 路径通常
  只有单分隔符。`snapshot_wechat_pids` 与 `launch_targets` 用该函数比较路径，
  导致新进程和运行实例都匹配失败 → 判定超时，列表也无实例。
- 修复（feat/v1.4-reliability）：`normalized_path` 折叠重复分隔符；
  `build_info` 对检测路径做 canonicalize 并去掉 `\\?\` 前缀，保证展示与比较一致；
  新增单测。
- 状态：代码已修复，**需用 v1.4 Windows 构建在真机复测**后才能标记通过。

## 说明

- Windows 上已安装的 v1.3.0/v1.3.1 界面仍是旧逻辑（设置页同时显示「立即更新」和「前往下载」）；
  v1.4 起才会按「失败后才显示前往下载」的规则展示。
- Windows v1.4 的启动判定、关闭与进程身份逻辑仍需新版本真机验证，不属于本次更新走查范围。
