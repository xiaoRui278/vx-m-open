// 自动更新下载通道：Tauri 内走 updater 插件；浏览器预览环境全部静默降级。
// 「有没有新版」的判断不走这里——那由 appStore 的官网/GitHub 版本号比对负责，
// 本模块只在用户点「立即更新」后才连 updater endpoint 下载。
// 通道与签名公钥配置见 src-tauri/tauri.conf.json 的 plugins.updater。
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";

export const updaterAvailable =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export interface DownloadProgress {
  /** 0-100，未知总大小时为 -1 */
  percent: number;
}

export interface InstallOptions {
  /** 横幅版本；update.version 与其不一致时拒装（防通道分歧装错版本） */
  expectedVersion: string;
  onProgress: (p: DownloadProgress) => void;
}

/** 下载并安装更新，完成后自动重启。任何异常向上抛出由调用方提示降级 */
export async function installUpdate(opts: InstallOptions): Promise<void> {
  if (!updaterAvailable) throw new Error("updater unavailable");
  const update: Update | null = await check({ timeout: 5000 });
  if (!update) throw new Error("no update available");
  if (update.version !== opts.expectedVersion) {
    throw new Error(
      `更新通道版本（${update.version}）与提示版本（${opts.expectedVersion}）不一致，已拒绝安装`,
    );
  }
  let total = 0;
  let received = 0;
  await update.downloadAndInstall((event) => {
    switch (event.event) {
      case "Started":
        total = event.data.contentLength ?? 0;
        break;
      case "Progress":
        received += event.data.chunkLength;
        opts.onProgress({
          percent: total > 0 ? Math.min(99, Math.round((received / total) * 100)) : -1,
        });
        break;
      case "Finished":
        opts.onProgress({ percent: 100 });
        break;
    }
  });
  // Windows 下安装器自带重启，relaunch 仅对 macOS/Linux 生效
  await relaunch();
}
