//! 本机 gh CLI 桥接（Star 提醒，v1.7）：仅两个固定命令。
//!
//! 安全边界：
//! - 命令行参数全部硬编码（仓库常量 `GH_REPO`），不接任何用户输入；
//! - 只在用户点击提示按钮后才会调用 `gh_star_repo` —— **点击即授权，绝不自动 star**；
//! - `gh_star_status` 只读（GET），任何失败归一为 "unknown"，由前端回退浏览器。
//!
//! 三态归一（与前端约定）：`"starred"`（GET 200/204）| `"not_starred"`（GET 404）
//! | `"unknown"`（gh 不存在 / 未登录 / 超时 / 其他错误）。

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tauri::async_runtime::spawn_blocking;

/// 目标仓库（owner/repo），gh 参数中唯一的业务字段
const GH_REPO: &str = "xiaoRui278/vx-m-open";
/// gh 子进程超时（毫秒）：网络卡死时不阻塞提示流程
const GH_TIMEOUT_MS: u64 = 15_000;
/// 轮询子进程退出的间隔
const GH_POLL_INTERVAL_MS: u64 = 100;

/// gh 一次调用的结果：ok = 退出码 0；stderr 供失败归一
struct GhOutcome {
    ok: bool,
    stderr: String,
}

/// 运行 gh 子进程（15 秒超时轮询，超时即 kill）。
/// 注意：`Command::new("gh")` 在 Windows 上自动补 `.exe`（PATH 查找），无需区分平台。
/// Err = gh 不存在 / 超时 / IO 异常（调用方归一 "unknown" 或回退浏览器）。
fn run_gh(args: &[&str]) -> Result<GhOutcome, String> {
    let mut child = Command::new("gh")
        .args(args)
        // GET 的响应体不消费（只看退出码），stdout 直接丢弃防管道积压
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("gh 不可用：{e}"))?;
    let deadline = Instant::now() + Duration::from_millis(GH_TIMEOUT_MS);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("gh 执行超时".into());
                }
                std::thread::sleep(Duration::from_millis(GH_POLL_INTERVAL_MS));
            }
            Err(e) => return Err(format!("gh 等待失败：{e}")),
        }
    };
    // gh api 的错误输出极小（几行），退出后再收口不会积压管道
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    Ok(GhOutcome {
        ok: status.success(),
        stderr,
    })
}

/// GET `user/starred/{repo}` 失败输出归一：gh 对 HTTP 404 的报错文案为
/// 「gh: Not Found (HTTP 404)」/「HTTP 404: Not Found (url)」（跨版本两种形态），
/// 均含 "404" 与 "not found"；其余（未登录、网络等）一律未知。
fn classify_get_failure(stderr: &str) -> &'static str {
    let s = stderr.to_ascii_lowercase();
    if s.contains("404") && s.contains("not found") {
        "not_starred"
    } else {
        "unknown"
    }
}

/// 状态三态归一（纯函数，便于单测；不触达子进程）
fn normalize_star_status(res: Result<GhOutcome, String>) -> &'static str {
    match res {
        Err(_) => "unknown",
        Ok(GhOutcome { ok: true, .. }) => "starred",
        Ok(GhOutcome { ok: false, stderr }) => classify_get_failure(&stderr),
    }
}

/// Star 状态查询（只读）：任何失败归一 "unknown"，不报错打断前端流程
pub fn star_status_blocking() -> String {
    normalize_star_status(run_gh(&["api", &format!("user/starred/{GH_REPO}")])).into()
}

#[tauri::command]
pub async fn gh_star_status() -> Result<String, String> {
    spawn_blocking(star_status_blocking)
        .await
        .map_err(|e| format!("任务执行失败：{e}"))
}

/// PUT star 失败信息取首行（stderr 多行时只留关键句，避免长串进前端 toast）
fn first_line(stderr: &str) -> &str {
    stderr.trim().lines().next().unwrap_or("未知错误")
}

/// 点击按钮后的直 star（用户点击 = 授权动作，绝不自动调用）。
/// Ok(true) = 成功；Err = gh 缺失 / 失败 / 超时（前端回退浏览器）。
pub fn star_repo_blocking() -> Result<bool, String> {
    run_gh(&["api", "--method", "PUT", &format!("user/starred/{GH_REPO}")]).and_then(|o| {
        if o.ok {
            Ok(true)
        } else {
            Err(format!("gh star 失败：{}", first_line(&o.stderr)))
        }
    })
}

#[tauri::command]
pub async fn gh_star_repo() -> Result<bool, String> {
    spawn_blocking(star_repo_blocking)
        .await
        .map_err(|e| format!("任务执行失败：{e}"))?
}

#[cfg(test)]
mod tests {
    use super::{classify_get_failure, first_line, normalize_star_status, GhOutcome};

    #[test]
    fn get_failure_404_is_not_starred() {
        // gh 新版文案形态：gh: Not Found (HTTP 404)
        assert_eq!(
            classify_get_failure("gh: Not Found (HTTP 404)"),
            "not_starred"
        );
        // gh 旧版文案形态：HTTP 404: Not Found (url)
        assert_eq!(
            classify_get_failure(
                "HTTP 404: Not Found (https://api.github.com/user/starred/xiaoRui278/vx-m-open)"
            ),
            "not_starred"
        );
        // 大小写混合不漏判
        assert_eq!(
            classify_get_failure("gh: not found (http 404)"),
            "not_starred"
        );
    }

    #[test]
    fn get_failure_other_is_unknown() {
        // 未登录 / 网络错误 / gh 自身报错 / 空输出：一律未知 → 前端走浏览器回退
        assert_eq!(
            classify_get_failure(
                "gh: To use GitHub CLI in a GitHub Actions workflow, set the GH_TOKEN environment variable"
            ),
            "unknown"
        );
        assert_eq!(classify_get_failure("* Authentication required"), "unknown");
        assert_eq!(
            classify_get_failure("Get \"https://api.github.com\": dial tcp: timeout"),
            "unknown"
        );
        assert_eq!(classify_get_failure(""), "unknown");
    }

    #[test]
    fn normalize_status_matrix() {
        // GET 200/204 → 退出码 0 → 已 star
        assert_eq!(
            normalize_star_status(Ok(GhOutcome {
                ok: true,
                stderr: String::new()
            })),
            "starred"
        );
        // GET 404 → 未 star（前端走 gh 直 star 模式）
        assert_eq!(
            normalize_star_status(Ok(GhOutcome {
                ok: false,
                stderr: "gh: Not Found (HTTP 404)".into()
            })),
            "not_starred"
        );
        // 其余失败 → 未知（前端走浏览器回退模式）
        assert_eq!(
            normalize_star_status(Ok(GhOutcome {
                ok: false,
                stderr: "not logged in".into()
            })),
            "unknown"
        );
        // gh 不存在 / 超时 / IO 异常 → 未知
        assert_eq!(
            normalize_star_status(Err("gh 不可用：No such file".into())),
            "unknown"
        );
    }

    #[test]
    fn repo_failure_message_is_first_line() {
        assert_eq!(first_line("  line1\nline2\n"), "line1");
        assert_eq!(first_line(""), "未知错误");
    }
}
