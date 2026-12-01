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

## 说明

- Windows 上已安装的 v1.3.0/v1.3.1 界面仍是旧逻辑（设置页同时显示「立即更新」和「前往下载」）；
  v1.4 起才会按「失败后才显示前往下载」的规则展示。
- Windows v1.4 的启动判定、关闭与进程身份逻辑仍需新版本真机验证，不属于本次更新走查范围。
