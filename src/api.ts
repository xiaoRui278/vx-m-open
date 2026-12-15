import { invoke } from "@tauri-apps/api/core";
import type { LaunchTarget, ProfileSummary, ProfileTargets, RemoteStatusSnapshot, WeChatInfo } from "./types";
import { isWindows } from "./platform";

/* —— 浏览器预览夹具（pnpm dev 用普通浏览器直接查看 UI；Tauri 内零影响）—— */
export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const MOCK_NOW = Math.floor(Date.now() / 1000);

const MOCK_TARGETS_MAC: LaunchTarget[] = [
  {
    path: "/Applications/WeChat.app",
    appName: "WeChat",
    label: "WeChat",
    version: "4.1.5.16",
    isMain: true,
    running: true,
    pid: 4821,
    startedAt: MOCK_NOW - 5400,
    outdated: false,
    instanceCount: 2,
    profileId: "wechat",
    slotId: null,
    slotNumber: null,
  },
  {
    path: "/Applications/WeChat 工作号.app",
    appName: "WeChat",
    label: "工作号",
    version: "4.1.5.16",
    isMain: false,
    running: true,
    pid: 5107,
    startedAt: MOCK_NOW - 1200,
    outdated: false,
    instanceCount: 0,
    profileId: "wechat",
    slotId: null,
    slotNumber: null,
  },
  {
    path: "/Applications/WeChat 测试号（这是一个非常长的备注名称用来验证换行）.app",
    appName: "WeChat",
    label: "测试号（这是一个非常长的备注名称用来验证换行）",
    version: "4.0.3.99",
    isMain: false,
    running: false,
    pid: null,
    startedAt: null,
    outdated: true,
    instanceCount: 0,
    profileId: "wechat",
    slotId: null,
    slotNumber: null,
  },
];

const MOCK_WIN_TARGETS: LaunchTarget[] = [
  {
    path: "C:\\Program Files\\Tencent\\Weixin\\Weixin.exe",
    appName: "Weixin.exe",
    label: "WeChat",
    version: "4.1.5.16",
    isMain: true,
    running: true,
    pid: 9001,
    startedAt: MOCK_NOW - 7200,
    outdated: false,
    instanceCount: 2,
    profileId: "wechat",
    slotId: null,
    slotNumber: null,
  },
  {
    path: "C:\\Program Files\\Tencent\\Weixin\\Weixin.exe",
    appName: "",
    label: "工作号",
    version: "4.1.5.16",
    isMain: false,
    running: true,
    pid: 9101,
    startedAt: MOCK_NOW - 5000,
    outdated: false,
    instanceCount: 1,
    profileId: "wechat",
    slotId: "mock-1",
    slotNumber: 1,
  },
  {
    path: "C:\\Program Files\\Tencent\\Weixin\\Weixin.exe",
    appName: "",
    label: "",
    version: "4.1.5.16",
    isMain: false,
    running: false,
    pid: null,
    startedAt: null,
    outdated: false,
    instanceCount: 0,
    profileId: "wechat",
    slotId: "mock-2",
    slotNumber: 2,
  },
  {
    path: "C:\\Program Files\\Tencent\\Weixin\\Weixin.exe",
    appName: "",
    label: "",
    version: "4.1.5.16",
    isMain: false,
    running: true,
    pid: 9201,
    startedAt: MOCK_NOW - 900,
    outdated: false,
    instanceCount: 1,
    profileId: "wechat",
    slotId: null,
    slotNumber: null,
  },
];

const MOCK_WECHAT: WeChatInfo = {
  installed: true,
  path: "/Applications/WeChat.app",
  version: "4.1.5.16",
  bundleId: "com.tencent.xinWeChat",
};

const MOCK_WECHAT_WIN: WeChatInfo = {
  installed: true,
  path: "C:\\Program Files\\Tencent\\Weixin\\Weixin.exe",
  version: "4.1.5.16",
  bundleId: null,
};

// MOCK_PROFILES 的 lark 可用性直接复用 platform.ts 的 isWindows（UA 或 ?win 预览参数）
const MOCK_PROFILES: ProfileSummary[] = [
  {
    profileId: "wechat",
    nameZh: "微信",
    nameEn: "WeChat",
    capabilities: { canCreate: true, canDelete: true, canRebuild: true, canGroup: false },
    availableOnCurrentPlatform: true,
  },
  {
    profileId: "lark",
    nameZh: "飞书",
    nameEn: "Feishu",
    capabilities: { canCreate: true, canDelete: true, canRebuild: true, canGroup: false },
    // lark Windows 块为 PoC 测试声明（mutex 策略，真机验证用）；mock 固定保持
    // macOS 态（?win 走查不支持态的能力），PoC 去留不联动 mock
    availableOnCurrentPlatform: !isWindows,
    // 与 lark.json 内置本地默认一致（离线/未同步清单时前端达限提示的兜底口径）
    maxInstances: 2,
  },
];

const MOCK_LARK: WeChatInfo = {
  installed: true,
  path: "/Applications/Lark.app",
  version: "131.0.6778.268",
  bundleId: "com.electron.lark",
};

const MOCK_LARK_TARGETS: LaunchTarget[] = [
  {
    path: "/Applications/Lark.app",
    appName: "Lark",
    label: "Feishu",
    version: "131.0.6778.268",
    isMain: true,
    running: true,
    pid: 6101,
    startedAt: MOCK_NOW - 3600,
    outdated: false,
    instanceCount: 1,
    profileId: "lark",
    slotId: null,
    slotNumber: null,
  },
  {
    path: "/Applications/Lark 工作号.app",
    appName: "Lark",
    label: "飞书小号",
    version: "131.0.6778.268",
    isMain: false,
    running: false,
    pid: null,
    startedAt: null,
    outdated: false,
    instanceCount: 0,
    profileId: "lark",
    slotId: null,
    slotNumber: null,
  },
];

async function previewInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  await new Promise((r) => setTimeout(r, 150));
  switch (cmd) {
    case "detect_profile": {
      if (args?.profileId === "lark") return MOCK_LARK as T;
      return (isWindows ? MOCK_WECHAT_WIN : MOCK_WECHAT) as T;
    }
    case "list_profiles":
      return MOCK_PROFILES as T;
    case "list_launch_targets": {
      const isLark = args?.profileId === "lark";
      const targets = (
        isLark ? MOCK_LARK_TARGETS : (isWindows ? MOCK_WIN_TARGETS : MOCK_TARGETS_MAC)
      ) as LaunchTarget[];
      const mock: ProfileTargets = {
        profileId: isLark ? "lark" : "wechat",
        profileNameZh: isLark ? "飞书" : "微信",
        profileNameEn: isLark ? "Feishu" : "WeChat",
        capabilities: { canCreate: true, canDelete: true, canRebuild: true, canGroup: false },
        targets,
      };
      return mock as T;
    }
    case "rebuild_all":
      return 2 as T;
    case "check_remote_status":
      return {
        statuses: {},
        source: "default",
        fetchedAt: null,
        stale: false,
      } as T;
    case "gh_star_status": {
      // 预览 mock：localStorage 设 vxmoMockGhStar = starred | not_starred | unknown（默认 unknown）
      return (localStorage.getItem("vxmoMockGhStar") ?? "unknown") as T;
    }
    case "gh_star_repo":
      return true as T;
    default:
      return undefined as T;
  }
}

const call = inTauri
  ? invoke
  : (((cmd: string, args?: Record<string, unknown>) => previewInvoke(cmd, args)) as unknown as typeof invoke);

export const detectProfile = (profileId: string) => call<WeChatInfo>("detect_profile", { profileId });

export const checkRemoteStatus = () =>
  call<RemoteStatusSnapshot>("check_remote_status");

export const listProfiles = () => call<ProfileSummary[]>("list_profiles");

export const listLaunchTargets = (profileId: string) =>
  call<ProfileTargets>("list_launch_targets", { profileId });

export const launchInstance = (profileId: string, path: string, slotId?: string, name?: string) =>
  call<void>("launch_instance", { profileId, path, slotId: slotId ?? undefined, name: name ?? undefined });

export const activateInstance = (profileId: string, path: string, pid: number | null, startedAt: number | null) =>
  call<void>("activate_instance", { profileId, path, pid: pid ?? undefined, startedAt: startedAt ?? undefined });

export const terminateInstance = (profileId: string, pid: number, startedAt: number) =>
  call<void>("terminate_instance", { profileId, pid, startedAt });

export const generateCopy = (profileId: string, name: string) =>
  call<void>("generate_copy", { profileId, name });

export const renameCopy = (profileId: string, path: string, newName: string) =>
  call<void>("rename_copy", { profileId, path, newName });

export const deleteCopy = (profileId: string, path: string) =>
  call<void>("delete_copy", { profileId, path });

export const rebuildCopy = (profileId: string, path: string) =>
  call<void>("rebuild_copy", { profileId, path });

export const setMainAlias = (profileId: string, name: string) =>
  call<void>("set_main_alias", { profileId, name });

export const renameInstanceSlot = (profileId: string, slotId: string, name: string) =>
  call<void>("rename_instance_slot", { profileId, slotId, name });

export const deleteInstanceSlot = (profileId: string, slotId: string) =>
  call<void>("delete_instance_slot", { profileId, slotId });

export const adoptInstance = (profileId: string, pid: number, startedAt: number) =>
  call<void>("adopt_instance", { profileId, pid, startedAt });

export const rebuildAll = (profileId: string) => call<number>("rebuild_all", { profileId });

export const openUrl = (url: string) => call<void>("open_url", { url });

/** 本机 gh CLI：star 状态查询（"starred" | "not_starred" | "unknown"） */
export const ghStarStatus = () => call<string>("gh_star_status");

/** 本机 gh CLI：直 star（仅在用户点击提示按钮后调用——点击即授权） */
export const ghStarRepo = () => call<boolean>("gh_star_repo");
