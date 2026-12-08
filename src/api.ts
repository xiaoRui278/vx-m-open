import { invoke } from "@tauri-apps/api/core";
import type { LaunchTarget, ProfileTargets, RemoteStatusSnapshot, WeChatInfo } from "./types";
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

// dev-only（Task 8b）：示例应用 profile 夹具，仅 pnpm dev 浏览器预览用。
// release 构建下 DEV 被 Vite 静态替换为 false，夹具与 sample 分支一并被编译剔除
const MOCK_SAMPLE: ProfileTargets | null = import.meta.env.DEV
  ? {
      profileId: "sample",
      profileNameZh: "示例应用",
      profileNameEn: "Sample App",
      capabilities: { canCreate: true, canDelete: true, canRebuild: true, canGroup: false },
      targets: isWindows
        ? [
            {
              path: "C:\\Windows\\System32\\notepad.exe",
              appName: "Notepad.exe",
              label: "Notepad",
              version: "10.0.26100",
              isMain: true,
              running: true,
              pid: 7001,
              startedAt: MOCK_NOW - 800,
              outdated: false,
              instanceCount: 1,
              profileId: "sample",
              slotId: null,
              slotNumber: null,
            },
            {
              path: "C:\\Windows\\System32\\notepad.exe",
              appName: "Notepad.exe",
              label: "",
              version: "10.0.26100",
              isMain: false,
              running: false,
              pid: null,
              startedAt: null,
              outdated: false,
              instanceCount: 0,
              profileId: "sample",
              slotId: null,
              slotNumber: null,
            },
          ]
        : [
            {
              path: "/System/Applications/TextEdit.app",
              appName: "TextEdit",
              label: "TextEdit",
              version: "4.1",
              isMain: true,
              running: true,
              pid: 7001,
              startedAt: MOCK_NOW - 800,
              outdated: false,
              instanceCount: 1,
              profileId: "sample",
              slotId: null,
              slotNumber: null,
            },
            {
              path: "/Applications/TextEdit 副本 2.app",
              appName: "TextEdit",
              label: "TextEdit 副本 2",
              version: "4.1",
              isMain: false,
              running: false,
              pid: null,
              startedAt: null,
              outdated: false,
              instanceCount: 0,
              profileId: "sample",
              slotId: null,
              slotNumber: null,
            },
          ],
    }
  : null;

async function previewInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  await new Promise((r) => setTimeout(r, 150));
  switch (cmd) {
    case "detect_profile":
      return (isWindows ? MOCK_WECHAT_WIN : MOCK_WECHAT) as T;
    case "list_launch_targets": {
      if (import.meta.env.DEV && args?.profileId === "sample" && MOCK_SAMPLE) {
        return MOCK_SAMPLE as T;
      }
      const targets = (isWindows ? MOCK_WIN_TARGETS : MOCK_TARGETS_MAC) as LaunchTarget[];
      const mock: ProfileTargets = {
        profileId: "wechat",
        profileNameZh: "微信",
        profileNameEn: "WeChat",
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
