import { invoke } from "@tauri-apps/api/core";
import type { LaunchTarget, RemoteStatusSnapshot, WeChatInfo } from "./types";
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

async function previewInvoke<T>(cmd: string): Promise<T> {
  await new Promise((r) => setTimeout(r, 150));
  switch (cmd) {
    case "detect_wechat":
      return (isWindows ? MOCK_WECHAT_WIN : MOCK_WECHAT) as T;
    case "list_launch_targets":
      return (isWindows ? MOCK_WIN_TARGETS : MOCK_TARGETS_MAC) as T;
    case "rebuild_all":
      return 2 as T;
    case "check_remote_status":
      return {
        statuses: {},
        source: "default",
        fetchedAt: null,
        stale: false,
      } as T;
    default:
      return undefined as T;
  }
}

const call = inTauri
  ? invoke
  : (((cmd: string) => previewInvoke(cmd)) as unknown as typeof invoke);

export const detectWechat = () => call<WeChatInfo>("detect_wechat");

export const checkRemoteStatus = () =>
  call<RemoteStatusSnapshot>("check_remote_status");

export const listLaunchTargets = () => call<LaunchTarget[]>("list_launch_targets");

export const launchInstance = (path: string, slotId?: string, name?: string) =>
  call<void>("launch_instance", { path, slotId: slotId ?? undefined, name: name ?? undefined });

export const activateInstance = (path: string, pid: number | null, startedAt: number | null) =>
  call<void>("activate_instance", { path, pid: pid ?? undefined, startedAt: startedAt ?? undefined });

export const terminateInstance = (pid: number, startedAt: number) =>
  call<void>("terminate_instance", { pid, startedAt });

export const generateCopy = (name: string) =>
  call<void>("generate_copy", { name });

export const renameCopy = (path: string, newName: string) =>
  call<void>("rename_copy", { path, newName });

export const deleteCopy = (path: string) => call<void>("delete_copy", { path });

export const rebuildCopy = (path: string) => call<void>("rebuild_copy", { path });

export const setMainAlias = (name: string) =>
  call<void>("set_main_alias", { name });

export const renameInstanceSlot = (slotId: string, name: string) =>
  call<void>("rename_instance_slot", { slotId, name });

export const deleteInstanceSlot = (slotId: string) =>
  call<void>("delete_instance_slot", { slotId });

export const adoptInstance = (pid: number, startedAt: number) =>
  call<void>("adopt_instance", { pid, startedAt });

export const rebuildAll = () => call<number>("rebuild_all");

export const openUrl = (url: string) => call<void>("open_url", { url });
