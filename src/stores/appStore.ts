import { defineStore } from "pinia";
import { getVersion } from "@tauri-apps/api/app";
import * as api from "../api";
import { installUpdate, updaterAvailable } from "../updater";
import { locale, t } from "../i18n";
import type { LaunchTarget, ProfileCapabilities, ProfileSummary, ProfileTargets, RemoteProfileStatus, WeChatInfo } from "../types";
import { inTauri } from "../api";
import { isWindows } from "../platform";

let pollTimer: ReturnType<typeof setInterval> | null = null;
let manifestTimer: ReturnType<typeof setInterval> | null = null;
let visBound = false;

export const GITHUB_URL = "https://github.com/xiaoRui278/vx-m-open";
export const SITE_URL = "https://vxmo.cting.vip";
const CHECK_TIMEOUT_MS = 5000;
/** 远程兼容清单刷新周期（启动后一次 + 每 10 分钟 + 回前台） */
const MANIFEST_INTERVAL_MS = 10 * 60 * 1000;
const MANIFEST_STATUSES = ["ok", "degraded", "broken", "disabled"];

/* —— Star 提醒状态机（v1.7）：全部状态纯 localStorage，零遥测零上报 ——
   键前缀 vxm. 与仓库存量真实状态键统一（vxmo. 前缀留给预览 mock 键） */
const OPS_COUNT_KEY = "vxm.opsCount";
const OPS_VERSION_KEY = "vxm.opsVersion";
const STAR_SHOWN_KEY = "vxm.starPromptShownVersion";
/** 触发阈值：本版本累计成功操作数 */
const OPS_THRESHOLD = 3;
/** 提示横幅自动消失时长 */
const STAR_PROMPT_TIMEOUT_MS = 20_000;
let starPromptTimer: ReturnType<typeof setTimeout> | 0 = 0;

/** localStorage 读兜底（隐私模式等场景静默降级：放弃提醒，不影响主流程） */
function lsGet(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** 本版本累计成功操作数是否达阈值（opsVersion 不匹配 = 版本刚切换，计 0） */
function opsCountReached(version: string, threshold: number): boolean {
  if (lsGet(OPS_VERSION_KEY) !== version) return false;
  const n = Number(lsGet(OPS_COUNT_KEY));
  return Number.isFinite(n) && n >= threshold;
}

export const useAppStore = defineStore("app", {
  state: () => ({
    info: null as WeChatInfo | null,
    /** 当前 Profile 元信息（含 capabilities）；按 activeProfileId 拉取（v1.7 起随切换器变更） */
    profileInfo: null as ProfileTargets | null,
    /** 应用切换器数据源（list_profiles，编译期静态数据，启动后拉取一次） */
    profiles: [] as ProfileSummary[],
    /** 当前激活的应用 profile；实例数据请求一律以此为准 */
    activeProfileId: "wechat",
    targets: [] as LaunchTarget[],
    busy: false,
    busyText: "",
    message: "",
    messageType: "info" as "info" | "error",
    messageTimer: 0 as ReturnType<typeof setTimeout> | 0,
    appVersion: "",
    updateAvailable: false,
    updateVersion: "",
    updateNotes: "",
    updateViaUpdater: false,
    /** 更新下载进度（v1.5）：null = 非下载态；-1 = 总大小未知；0-100 进横幅 */
    updateProgress: null as number | null,
    /** 远程兼容状态来源（v1.5）：null = 首次拉取前 */
    manifestSource: null as "fresh" | "cache" | "default" | null,
    manifestFetchedAt: null as number | null,
    manifestStale: false,
    profileStatus: {} as Record<string, RemoteProfileStatus>,
    stars: null as number | null,
    /** Star 提醒横幅（v1.7）：null = 未展示；"gh" = 本机 gh 可用点击直 star；"web" = 跳浏览器 */
    starPrompt: null as null | "gh" | "web",
  }),
  getters: {
    /** UI 层 profile 列表：滤掉 dev-only sample（release 构建无 sample 是编译期事实） */
    visibleProfiles(state): ProfileSummary[] {
      return state.profiles.filter((p) => p.profileId !== "sample");
    },
    /** 当前激活 profile 的概要；列表未取到（首次加载前/失败）为 null */
    activeProfile(state): ProfileSummary | null {
      return state.profiles.find((p) => p.profileId === state.activeProfileId) ?? null;
    },
    /** 激活 profile 是否声明当前平台；概要未取到时按可用兜底（不闪引导块） */
    activeSupported(): boolean {
      return this.activeProfile?.availableOnCurrentPlatform ?? true;
    },
    /** 激活 profile 显示名（按界面语言） */
    activeProfileName(): string {
      const p = this.activeProfile;
      if (!p) return locale.value === "en" ? "WeChat" : "微信";
      return locale.value === "en" ? p.nameEn : p.nameZh;
    },
    /** 激活 profile 的远程兼容状态；无清单/解析失败/条目不适用 = ok（与 v1.2 行为一致） */
    activeStatus(state): RemoteProfileStatus {
      return state.profileStatus[state.activeProfileId] ?? { status: "ok", message: null };
    },
    /** 激活 profile 在当前平台的实例数上限（manifest maxInstances 两形态归一）：
     *  数字 = 全平台统一上限（lark）；对象 = 按当前平台取键，键缺省 = 该平台不限
     *  （微信 {"windows":4} → Windows 4 / macOS null）；远程条目未下发时回退
     *  ProfileSummary.maxInstances 本地默认（lark.json，离线/从未同步清单场景，
     *  与后端 effective_max_instances 同口径）；两者皆无 = null（不限） */
    activeMaxInstances(state): number | null {
      const raw = state.profileStatus[state.activeProfileId]?.maxInstances;
      // 注意：对象形态缺当前平台键 = 远程明确「不限该平台」，不回退本地默认（远程语义优先）
      if (typeof raw === "number") return raw;
      if (raw !== undefined) return (isWindows ? raw.windows : raw.macos) ?? null;
      return this.activeProfile?.maxInstances ?? null;
    },
    /** 当前 Profile 的能力开关；未取到（首次加载前/失败）视为全关，按钮按门控规则隐藏 */
    caps(state): ProfileCapabilities {
      return (
        state.profileInfo?.capabilities ?? {
          canCreate: false,
          canDelete: false,
          canRebuild: false,
          canGroup: false,
        }
      );
    },
    /** 侧边栏 star 徽章文案：110.9K / 987；未取到（失败或限流）为空 → 隐藏徽章回退图标 */
    starsText(state): string {
      const n = state.stars;
      if (n === null) return "";
      if (n >= 1000) return `${(n / 1000).toFixed(1).replace(/\.0$/, "")}K`;
      return String(n);
    },
  },
  actions: {
    async refreshAll() {
      try {
        // 编译期静态数据，只拉一次；失败则下次轮询重试
        if (this.profiles.length === 0) {
          this.profiles = await api.listProfiles();
        }
        const pid = this.activeProfileId;
        const active = this.activeProfile;
        // 不支持态：发起请求前拦截，不发实例数据 IPC（listLaunchTargets 会报引擎错误）
        if (active && !active.availableOnCurrentPlatform) {
          this.info = null;
          this.profileInfo = null;
          this.targets = [];
          return;
        }
        const [info, profile] = await Promise.all([
          api.detectProfile(pid),
          api.listLaunchTargets(pid),
        ]);
        // 切换竞态防护：响应回来时激活 profile 已变，丢弃旧数据
        if (this.activeProfileId !== pid) return;
        this.info = info;
        this.profileInfo = profile;
        this.targets = profile.targets;
      } catch (e) {
        this.showMessage(String(e), "error");
      }
    },
    /** 切换激活 profile：置 active → 清实例数据 → 重拉（轮询目标随 activeProfileId 变更） */
    switchProfile(id: string) {
      if (this.activeProfileId === id) return;
      this.activeProfileId = id;
      this.info = null;
      this.profileInfo = null;
      this.targets = [];
      void this.refreshAll();
    },
    showMessage(msg: string, type: "info" | "error") {
      this.message = msg;
      this.messageType = type;
      if (this.messageTimer) clearTimeout(this.messageTimer);
      this.messageTimer = setTimeout(() => (this.message = ""), 6000);
    },
    clearMessage() {
      this.message = "";
    },
    /** 长操作通用包装：busy 提示 + 完成后刷新。成功即计一次成功操作（Star 提醒触发用，失败不计） */
    async runLong(text: string, fn: () => Promise<void>) {
      this.busy = true;
      this.busyText = text;
      try {
        await fn();
        this.recordOp();
        await this.refreshAll();
      } catch (e) {
        this.showMessage(String(e), "error");
      } finally {
        this.busy = false;
        this.busyText = "";
      }
    },
    /** 成功操作计数（Star 提醒触发用）：仅写 localStorage，版本切换自动清零。
     *  挂在 runLong 成功收尾、activate 成功与 create/rebuildAll 显式成功路径 */
    recordOp() {
      if (!this.appVersion) return;
      try {
        if (lsGet(OPS_VERSION_KEY) !== this.appVersion) {
          localStorage.setItem(OPS_VERSION_KEY, this.appVersion);
          localStorage.setItem(OPS_COUNT_KEY, "1");
        } else {
          const n = Number(lsGet(OPS_COUNT_KEY));
          localStorage.setItem(OPS_COUNT_KEY, String(Number.isFinite(n) ? n + 1 : 1));
        }
      } catch {
        /* localStorage 不可用：放弃提醒 */
      }
      void this.maybeShowStarPrompt();
    },
    /** Star 提醒评估：本版本累计 ≥ 3 次成功操作且本版本未提示过才触发。
     *  弹出或静默跳过即标记本版本已提示——每版本一次，无论用户点没点。
     *  gh 三态：starred 静默跳过（不打扰支持者）/ not_starred 直 star 模式 /
     *  unknown（gh 缺失、未登录、超时）浏览器回退模式。 */
    async maybeShowStarPrompt() {
      if (this.starPrompt || !this.appVersion) return;
      if (lsGet(STAR_SHOWN_KEY) === this.appVersion) return;
      if (!opsCountReached(this.appVersion, OPS_THRESHOLD)) return;
      try {
        localStorage.setItem(STAR_SHOWN_KEY, this.appVersion);
      } catch {
        /* 写不进则本轮靠 starPrompt 状态防重复 */
      }
      let mode: "gh" | "web" = "web";
      try {
        const status = await api.ghStarStatus();
        if (status === "starred") return; // 已 star：静默跳过
        if (status === "not_starred") mode = "gh";
      } catch {
        /* gh 桥接异常：浏览器回退 */
      }
      this.starPrompt = mode;
      if (starPromptTimer) clearTimeout(starPromptTimer);
      starPromptTimer = setTimeout(() => (this.starPrompt = null), STAR_PROMPT_TIMEOUT_MS);
    },
    dismissStarPrompt() {
      this.starPrompt = null;
      if (starPromptTimer) clearTimeout(starPromptTimer);
      starPromptTimer = 0;
    },
    /** 点「去点 Star」：gh 模式直接 star（用户点击 = 授权动作，绝不自动 star）；
     *  成功致谢，gh 失败与 web 模式一律回退打开仓库页 */
    async starNow() {
      const mode = this.starPrompt;
      this.dismissStarPrompt();
      if (mode === "gh") {
        try {
          if (await api.ghStarRepo()) {
            this.showMessage(t("starThanks"), "info");
            return;
          }
        } catch {
          /* gh 失败：回退浏览器 */
        }
      }
      void api.openUrl(GITHUB_URL);
    },
    async launch(path: string, slotId?: string, name?: string) {
      await this.runLong(t("launching"), async () => {
        await api.launchInstance(this.activeProfileId, path, slotId, name);
      });
    },
    async activate(path: string, pid: number | null, startedAt: number | null) {
      try {
        await api.activateInstance(this.activeProfileId, path, pid, startedAt);
        this.recordOp();
      } catch (e) {
        this.showMessage(String(e), "error");
      }
    },
    async terminate(pid: number, startedAt: number) {
      await this.runLong(t("close"), async () => {
        await api.terminateInstance(this.activeProfileId, pid, startedAt);
      });
    },
    async renameCopy(path: string, newName: string) {
      await this.runLong(t("saving"), async () => {
        await api.renameCopy(this.activeProfileId, path, newName);
      });
    },
    async deleteCopy(path: string) {
      await this.runLong(t("deleting"), async () => {
        await api.deleteCopy(this.activeProfileId, path);
      });
    },
    async rebuildCopy(path: string) {
      await this.runLong(t("rebuilding"), async () => {
        await api.rebuildCopy(this.activeProfileId, path);
        this.showMessage(t("rebuilt"), "info");
      });
    },
    async setMainAlias(name: string) {
      await this.runLong(t("saving"), async () => {
        await api.setMainAlias(this.activeProfileId, name);
      });
    },
    /** 重命名 Windows 实例槽位（关闭后仍保留） */
    async renameInstanceSlot(slotId: string, name: string) {
      await this.runLong(t("saving"), async () => {
        await api.renameInstanceSlot(this.activeProfileId, slotId, name);
      });
    },
    /** 删除已关闭的实例槽位（仅本工具内记录） */
    async deleteInstanceSlot(slotId: string) {
      await this.runLong(t("deleting"), async () => {
        await api.deleteInstanceSlot(this.activeProfileId, slotId);
      });
    },
    /** 把未关联的运行进程保存为实例槽位 */
    async adoptInstance(pid: number, startedAt: number) {
      await this.runLong(t("saving"), async () => {
        await api.adoptInstance(this.activeProfileId, pid, startedAt);
      });
    },
    /** 启动时读取应用版本并检查官网最新版本；版本就绪后评估 Star 提醒 */
    async initVersion() {
      try {
        // 浏览器预览无 Tauri 版本接口：固定 mock 版本号（对齐 api.ts 预览夹具哲学）
        this.appVersion = inTauri ? await getVersion() : "1.7.0";
      } catch {
        this.appVersion = "";
      }
      await this.checkUpdate();
      void this.maybeShowStarPrompt();
    },
    /** 拉取仓库 star 数（GitHub API 匿名请求，60 次/小时/IP 限流）；失败静默，徽章隐藏回退图标 */
    async fetchStars() {
      try {
        const data = (await fetchJsonWithTimeout(
          `${GITHUB_URL.replace("github.com", "api.github.com/repos")}`,
          { headers: { Accept: "application/vnd.github+json" } },
          CHECK_TIMEOUT_MS,
        )) as { stargazers_count?: number };
        if (typeof data.stargazers_count === "number") {
          this.stars = data.stargazers_count;
        }
      } catch {
        /* 限流、离线或响应异常：保持 null，侧边栏回退为普通 GitHub 图标 */
      }
    },
    /** 返回 "ok"（已是最新）/ "new"（有新版）/ "fail"（网络检查失败）。
     *  判断层保持现状：官网 latest.json 优先、GitHub 兜底（顺带匿名统计）。
     *  下载层（updater 通道）只在用户点「立即更新」时才连，见 updateNow。 */
    async checkUpdate(): Promise<"ok" | "new" | "fail"> {
      const { version, failed } = await fetchLatestVersion();
      if (failed) return "fail";
      if (version && isNewer(version, this.appVersion)) {
        this.updateVersion = version;
        this.updateNotes = "";
        this.updateViaUpdater = updaterAvailable;
        this.updateAvailable = true;
        return "new";
      }
      this.updateAvailable = false;
      return "ok";
    },
    /** 一键更新：连 updater 通道下载安装并重启。失败返回 false（横幅降级为"前往官网"）。
     *  不走 runLong：它内部吞异常且会触发 refreshAll，更新失败需要自己接住并降级。
     *  下载进度写 updateProgress 供横幅内联展示（v1.5），不再只在底部 busy-line 显示 */
    async updateNow(): Promise<boolean> {
      this.busy = true;
      this.updateProgress = -1;
      this.busyText = t("updatePreparing");
      try {
        await installUpdate({
          expectedVersion: this.updateVersion,
          onProgress: (p) => {
            this.updateProgress = p.percent;
            this.busyText = p.percent >= 0 ? t("updateDownloading", { percent: p.percent }) : t("updateDownloadingUnknown");
          },
        });
        return true; // relaunch 成功则进程已重启，走不到这行
      } catch (e) {
        this.updateViaUpdater = false;
        this.showMessage(String(e), "error");
        return false;
      } finally {
        this.busy = false;
        this.updateProgress = null;
        this.busyText = "";
      }
    },
    /** 拉取远程兼容状态（v1.5）：走后端验签 + 落盘缓存 + 门控，前端只展示。
     *  全程静默；IPC 失败保持现有状态不误锁。浏览器预览用 localStorage mock（键 vxmoMockManifest，v2 JSON） */
    async refreshManifest() {
      if (!inTauri) {
        const mock = localStorage.getItem("vxmoMockManifest");
        if (!mock) return;
        try {
          const raw = JSON.parse(mock) as { profiles?: Record<string, { status?: string; message?: RemoteProfileStatus["message"]; maxInstances?: RemoteProfileStatus["maxInstances"] }> };
          const out: Record<string, RemoteProfileStatus> = {};
          for (const [id, e] of Object.entries(raw.profiles ?? {})) {
            const status = MANIFEST_STATUSES.includes(e.status as string)
              ? (e.status as RemoteProfileStatus["status"])
              : undefined;
            if (!status) continue; // 未知 status 丢弃（与后端口径一致）
            out[id] = {
              status,
              message: e.message ?? null,
              maxInstances: normalizeMaxInstances(e.maxInstances),
            };
          }
          this.profileStatus = out;
          this.manifestSource = "fresh";
          this.manifestFetchedAt = Math.floor(Date.now() / 1000);
          this.manifestStale = false;
        } catch {
          /* mock 坏 JSON：保持现状 */
        }
        return;
      }
      try {
        const snap = await api.checkRemoteStatus();
        this.profileStatus = snap.statuses;
        this.manifestSource = snap.source;
        this.manifestFetchedAt = snap.fetchedAt;
        this.manifestStale = snap.stale;
      } catch {
        /* IPC 失败：保持现有 profileStatus 不变 */
      }
    },
    init() {
      void this.refreshAll();
      void this.initVersion();
      void this.refreshManifest();
      void this.fetchStars();
      if (pollTimer) clearInterval(pollTimer);
      pollTimer = setInterval(() => {
        // 窗口不可见时暂停轮询（Tauri 最小化/完全遮挡时 webview 不可见；部分环境可能始终 visible，仅优化失效无副作用）
        if (document.visibilityState !== "visible") return;
        if (!this.busy) void this.refreshAll();
      }, 3000);
      if (manifestTimer) clearInterval(manifestTimer);
      manifestTimer = setInterval(() => {
        if (document.visibilityState !== "visible") return;
        void this.refreshManifest();
      }, MANIFEST_INTERVAL_MS);
      if (!visBound) {
        visBound = true;
        document.addEventListener("visibilitychange", () => {
          if (document.visibilityState === "visible") {
            void this.refreshAll();
            void this.refreshManifest();
          }
        });
      }
    },
  },
});

/** mock 清单 maxInstances 归一化（与后端 parse_instance_cap 同口径）：
 *  数字 ≥ 1 → 原样；对象 → 仅收 windows/macos 键（值 ≥ 1），全坏/缺失 → undefined */
function normalizeMaxInstances(v: unknown): RemoteProfileStatus["maxInstances"] {
  if (typeof v === "number" && Number.isFinite(v) && v >= 1) return Math.floor(v);
  if (v !== null && typeof v === "object") {
    const o = v as Record<string, unknown>;
    const cap = (n: unknown): number | undefined =>
      typeof n === "number" && Number.isFinite(n) && n >= 1 ? Math.floor(n) : undefined;
    const windows = cap(o.windows);
    const macos = cap(o.macos);
    if (windows === undefined && macos === undefined) return undefined;
    return { ...(windows !== undefined && { windows }), ...(macos !== undefined && { macos }) };
  }
  return undefined;
}

/** fetch JSON + 超时中断（含响应体读取；AbortSignal.timeout 在 macOS 11 的 WKWebView 不可用，手动实现） */
async function fetchJsonWithTimeout(url: string, init: RequestInit, ms: number): Promise<unknown> {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), ms);
  try {
    const res = await fetch(url, { ...init, signal: ctrl.signal });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return await res.json();
  } finally {
    clearTimeout(timer);
  }
}

/** 取最新版本号：官网 latest.json 优先，GitHub Release 兜底；全部失败返回 failed: true */
async function fetchLatestVersion(): Promise<{ version: string; failed: boolean }> {
  try {
    const data = (await fetchJsonWithTimeout(
      `${SITE_URL}/latest.json`,
      { cache: "no-store" },
      CHECK_TIMEOUT_MS,
    )) as { version?: string };
    const version = (data.version ?? "").trim();
    if (version) return { version, failed: false };
  } catch {
    /* 官网未放开跨域、超时或响应异常，静默转兜底 */
  }
  try {
    const data = (await fetchJsonWithTimeout(
      `${GITHUB_URL.replace("github.com", "api.github.com/repos")}/releases/latest`,
      { headers: { Accept: "application/vnd.github+json" } },
      CHECK_TIMEOUT_MS,
    )) as { tag_name?: string };
    const version = (data.tag_name ?? "").replace(/^v/, "").trim();
    if (!version) return { version: "", failed: true };
    return { version, failed: false };
  } catch {
    return { version: "", failed: true };
  }
}

/** 语义化版本比较：a > b 返回 true */
function isNewer(a: string, b: string): boolean {
  const pa = a.split(".").map((n) => parseInt(n, 10) || 0);
  const pb = b.split(".").map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] ?? 0;
    const y = pb[i] ?? 0;
    if (x !== y) return x > y;
  }
  return false;
}
