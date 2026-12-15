export interface WeChatInfo {
  installed: boolean;
  path: string | null;
  version: string | null;
  bundleId: string | null;
}

/** 主程序或副本（含运行状态） */
export interface LaunchTarget {
  path: string;
  appName: string;
  label: string;
  version: string | null;
  isMain: boolean;
  running: boolean;
  pid: number | null;
  /** Unix 秒 */
  startedAt: number | null;
  /** 副本版本落后于主程序（微信升级后） */
  outdated: boolean;
  /** 运行实例数（Windows 主程序多开时 > 1；macOS 恒为 0 或 1） */
  instanceCount: number;
  /** 所属应用 profile（微信恒 "wechat"；切换器按此归组） */
  profileId: string;
  /** Windows 持久化槽位 id；macOS / 主程序 / 未关联进程为 null */
  slotId: string | null;
  /** 槽位创建序号（自动命名“实例 N”用） */
  slotNumber: number | null;
}

/** Profile 能力开关（后端 Capabilities 镜像） */
export interface ProfileCapabilities {
  canCreate: boolean;
  canDelete: boolean;
  canRebuild: boolean;
  canGroup: boolean;
}

/** list_launch_targets 返回：单个 Profile 的启动目标列表（附元信息，前端按 capabilities 渲染按钮） */
export interface ProfileTargets {
  profileId: string;
  profileNameZh: string;
  profileNameEn: string;
  capabilities: ProfileCapabilities;
  targets: LaunchTarget[];
}

/** list_profiles 返回：内置 Profile 概要（应用切换器数据源，v1.7）。
 *  ⚠️ 与 ProfileTargets 的 profileNameZh/profileNameEn 命名微差，两接口字段不可混用 */
export interface ProfileSummary {
  profileId: string;
  nameZh: string;
  nameEn: string;
  capabilities: ProfileCapabilities;
  /** 是否声明当前平台；false = 不支持态（UI 显示引导，不发起实例数据请求） */
  availableOnCurrentPlatform: boolean;
  /** 生效的实例数上限（总实例数含主程序）：远程清单值优先、本地 profile 默认兜底
   *  （离线/从未同步清单场景）；后端 effective 解析，null = 不限（微信路径零变化） */
  maxInstances?: number | null;
}

/** 远程兼容清单中单个 profile 的状态（v1.3，与 manifest 字段对齐） */
export type RemoteProfileStatusLevel = "ok" | "degraded" | "broken" | "disabled";

/** 远程兼容清单 message 字段（中英双语，与后端 LocalizedText 同构） */
export interface RemoteLocalizedMessage {
  zh: string;
  en: string;
}

/** 按平台的实例数上限（manifest maxInstances 对象形态）；键缺省 = 该平台不限 */
export interface PerPlatformMaxInstances {
  windows?: number;
  macos?: number;
}

/** 归一化后的 profile 远程状态；无清单/解析失败/条目不适用 = ok */
export interface RemoteProfileStatus {
  status: RemoteProfileStatusLevel;
  message: RemoteLocalizedMessage | null;
  /** 清单下发的实例数上限：数字 = 全平台统一（lark）；对象 = 按平台（微信 {"windows":4}）；
   *  未下发 = undefined（不限，微信 macOS 路径零变化） */
  maxInstances?: number | PerPlatformMaxInstances;
}

/** 后端验签后的远程兼容状态快照（v1.5） */
export interface RemoteStatusSnapshot {
  statuses: Record<string, RemoteProfileStatus>;
  /** fresh = 本次验签成功；cache = 落盘缓存；default = 从未成功（等价全 ok） */
  source: "fresh" | "cache" | "default";
  fetchedAt: number | null;
  stale: boolean;
}
