/**
 * 轻量 i18n：中文 / English，偏好持久化到 localStorage。
 * 默认语言跟随系统（zh 开头 → 中文，否则英文），可在设置中手动指定。
 */
import { ref } from "vue";

export type Locale = "zh" | "en";

const LOCALE_KEY = "vxm.locale";

function detectLocale(): Locale {
  const saved = localStorage.getItem(LOCALE_KEY);
  if (saved === "zh" || saved === "en") return saved;
  return navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en";
}

export const locale = ref<Locale>(detectLocale());

export function setLocale(l: Locale) {
  locale.value = l;
  localStorage.setItem(LOCALE_KEY, l);
}

const messages = {
  zh: {
    // 导航 / 页头
    navInstances: "实例管理",
    navSettings: "设置",
    instancesTitle: "实例管理",
    instancesSubMac: "创建{name}副本并管理多个账号的启动、改名与删除",
    instancesSubWin: "直接多开{name}本体，无需创建副本——每次启动新实例即可登录不同账号",
    settingsTitle: "设置",
    settingsSub: "语言、主题、路径与关于信息",

    // 环境检测（{name} = 当前激活应用名，切换器注入）
    appInstalled: "{name}已安装",
    appMissing: "未检测到{name}",
    appMissingMacHint: "请确认{name}已安装到 /Applications 目录",
    appMissingWinHint: "请确认{name}已安装（默认安装目录或注册表指定路径）",

    // 应用切换器（v1.7）：激活 profile 未声明当前平台时的引导态
    profileUnsupported: "{name}多开即将支持当前平台",

    // 实例（macOS）
    copiesLabel: "实例",
    createCopy: "创建副本",
    outdatedWarning: "{name}已升级，{n} 个副本版本落后，建议重建（账号数据保留）",
    rebuildAll: "全部重建",
    emptyTitle: "还没有任何实例",
    emptySub: "创建第一个副本，即可用另一个账号同时登录{name}",
    main: "主程序",
    copy: "副本",
    outdatedHint: "{name}升级后需重建副本",
    launch: "启动",
    activate: "激活",
    close: "关闭",
    rename: "改名",
    remark: "备注",
    remove: "删除",
    rebuild: "重建",
    startedAt: "{time} 启动",
    launchNew: "启动新实例",
    launching: "启动中…",
    macModel: "macOS · 副本模型",
    winModel: "Windows · 本体多开",

    // Windows 实例行
    winEmptyTitle: "还没有任何实例",
    winEmptySub: "点击上方「启动新实例」即可多开一个微信，用不同账号同时登录",
    instancesLabel: "实例",
    instance: "实例",
    instancesRunning: "{n} 个实例运行中",
    stopped: "已关闭",
    unbound: "未关联",
    launchSlot: "启动",
    adopt: "关联为实例",

    // 弹框
    cancel: "取消",
    confirm: "确定",
    createTitle: "创建副本",
    createHint:
      "克隆主程序并重签名，生成独立数据目录的副本，创建后可在启动台 / Dock 直接看到此名字",
    instanceCapHint: "{name} 最多支持 {max} 个实例同时在线（主程序 + {copies} 个副本），暂不支持更多",
    wechatCapHint: "Windows 微信单设备最多同时登录 {max} 个账号（微信限制）",
    createPlaceholder: "输入名字，如：工作号",
    renameTitle: "重命名「{name}」",
    renameHint: "名字会同步显示在 Finder / 启动台 / Dock，账号数据不受影响",
    aliasTitle: "设置主程序备注",
    aliasHint: "备注名仅在本工具内显示，不会修改微信本体",
    renameInstanceTitle: "重命名实例",
    slotNameHint: "名字仅在本工具内显示，关闭微信后仍会保留",
    save: "保存",
    deleteSlotTitle: "删除实例「{name}」",
    deleteSlotHint: "仅删除本工具中的实例记录，不影响微信本体与账号数据",
    deleteTitle: "删除「{name}」",
    deleteHint:
      "副本应用会移到废纸篓（可恢复），该账号的数据仍保留在独立容器中，不会丢失。",
    rebuildTitle: "重建「{name}」",
    rebuildHint: "将重新克隆当前版本的微信，名字与账号数据全部保留，无需重新登录。",
    deleting: "删除中…",
    creating: "创建中…",
    rebuilding: "重建中…",
    saving: "保存中…",
    defaultCopyName: "副本 {n}",

    // 创建进度弹框（标签表按激活 profile 的策略分档：微信 3 步 / ElectronPatch 4 步）
    progressTitle: "正在创建「{name}」",
    progressHint: "克隆并重签名通常需要约 10 秒，期间请勿退出应用。",
    stepClone: "克隆主程序（APFS）",
    stepBundle: "修改 Bundle ID",
    stepSign: "重签名副本",
    stepPatch: "补丁与封堵更新器",
    stepSignInfo: "改写签名信息",
    stepResign: "逐层重签",
    stepDone: "完成",

    // 全部重建进度弹框
    rebuildAllTitle: "正在重建落后副本",
    rebuildAllProgress: "正在重建「{label}」（{done}/{total}）",
    rebuildAllFinishing: "收尾中…",

    // Windows 备注弹框
    remarkPlaceholder: "输入备注名，如：主号",

    // 设置页
    groupGeneral: "常规",
    groupAbout: "关于",
    wechatPath: "微信路径",
    copyLocation: "副本位置",
    copyLocationVal: "/Applications（无写入权限时自动回退 ~/Applications）",
    detectMethod: "检测方式",
    detectMethodVal: "注册表（Software\\Tencent\\Weixin），回退默认安装目录",
    dataLocation: "数据位置",
    dataLocationVal:
      "微信本体安装目录，多开实例共享本体、各自独立登录，无副本文件",
    language: "语言",
    theme: "主题",
    themeSystem: "跟随系统",
    themeLight: "亮色",
    themeDark: "暗色",
    version: "版本",
    versionSuffixMac: "（macOS 副本管理）",
    versionSuffixWin: "（Windows 本体多开）",
    github: "GitHub",
    starsOnGitHub: "GitHub 上的 Star 数",
    website: "官网",
    statementVal: "开源工具，不修改微信本体、不注入、不碰网络协议；非官方第三方工具，与腾讯无关，请遵守微信用户协议",
    statementWinVal:
      "开源工具，启动时挂起进程并关闭单实例互斥体句柄，不修改微信本体、不注入、不碰网络协议；非官方第三方工具，与腾讯无关，请遵守微信用户协议",
    disclaimer: "声明",
    openProjectPage: "打开项目主页",
    checkUpdate: "检查更新",
    upToDate: "已是最新版本",
    updateAvailable: "发现新版本 v{version}",
    updateDownload: "前往下载",
    checking: "检查中…",
    checkFailed: "检查失败（网络不可用）",

    // 支持作者
    donateTitle: "支持作者",
    donateSub: "如果这个工具帮到了你，欢迎请作者喝杯咖啡～",
    donateWechat: "微信支付",
    donateAlipay: "支付宝",
    donateAfdian: "爱发电 · 按月或自选金额支持",

    // 更新横幅
    updateBanner: "VXMOpen v{version} 已发布，发现新版本可用",
    updateInstallNow: "立即更新",
    updatePreparing: "正在准备更新…",
    updateDownloading: "正在下载更新… {percent}%",
    updateDownloadingUnknown: "正在下载更新…",
    updateInstalling: "正在安装更新，应用即将重启",

    // 远程兼容清单（v1.3）：manifest 未带 message 时的兜底文案
    remoteDegraded: "微信兼容性降级：当前版本可能存在已知问题，功能仍可使用",
    remoteBroken: "当前微信版本与多开机制不兼容，已暂停新建实例，已有实例不受影响",
    remoteDisabled: "微信多开暂时不可用，操作入口已隐藏；已运行实例仍可激活和关闭",
    remoteStatusKey: "兼容状态",
    remoteSourceFresh: "已同步远程清单",
    remoteSourceCache: "来自 {date} 的缓存",
    remoteSourceDefault: "尚未同步，使用内置默认",
    remoteStale: "缓存已超过 7 天，建议联网刷新",

    // Toast / 状态（仅异步长任务完成与错误；可见结果静默——见 design.md）
    copyCreated: "副本「{name}」创建成功",
    rebuilt: "副本已重建为新版本，账号无需重新登录",
    rebuiltAll: "已重建 {n} 个副本",
    opFailed: "操作失败",
    winNoCopy: "Windows 端不支持副本操作",

    // Star 提醒（v1.7）：每版本一次轻提示，gh 可用直 star、否则跳浏览器
    starPrompt: "觉得 VXMOpen 好用？去 GitHub 点个 Star 支持我们",
    starAction: "去点 Star",
    starThanks: "感谢支持！",

    // 首次使用风险确认
    consentTitle: "使用须知与风险确认",
    consentRisk:
      "微信官方公告（2026-12-03）已明确将「账号多开」列为平台禁止行为，并依托技术识别机制开展专项清理。使用本工具多开微信可能触发风控，导致功能受限或封号，相关风险由你本人承担。",
    consentNature:
      "本工具为独立开源软件，与腾讯 / 微信无关；不修改微信本体、不注入、不接触登录凭证与聊天数据。",
    consentUsage:
      "请勿将本工具用于群控、批量营销、骚扰等违规用途；请遵守所在地区法律法规及微信用户协议。",
    consentMore: "查看完整免责声明",
    consentAccept: "我已知悉，同意并继续",
    consentGroupLark: "飞书多开（试点）",
    consentRiskLark:
      "飞书多开为非官方第三方方案：飞书平台规则禁止未经授权的第三方工具，请自行评估合规与账号风险。本工具不改动已安装的飞书原程序；创建的副本会修改数据目录名、封堵更新器并重新签名，副本需重新扫码登录。",
  },
  en: {
    navInstances: "Instances",
    navSettings: "Settings",
    instancesTitle: "Instance Manager",
    instancesSubMac: "Create {name} copies and manage launching, renaming and removal of multiple accounts",
    instancesSubWin: "Run multiple {name} instances directly — no copies needed, launch a new instance for each account",
    settingsTitle: "Settings",
    settingsSub: "Language, theme, paths and about",

    appInstalled: "{name} installed",
    appMissing: "{name} not detected",
    appMissingMacHint: "Make sure {name} is installed in /Applications",
    appMissingWinHint: "Make sure {name} is installed (default directory or registry path)",

    profileUnsupported: "Multi-instance for {name} is coming soon to this platform",

    copiesLabel: "Instances",
    createCopy: "Create Copy",
    outdatedWarning: "{name} has been updated. {n} copies are outdated — rebuild recommended (account data is kept)",
    rebuildAll: "Rebuild All",
    emptyTitle: "No instances yet",
    emptySub: "Create your first copy to sign in to {name} with another account",
    main: "Main",
    copy: "Copy",
    outdatedHint: "Rebuild required after {name} update",
    launch: "Launch",
    activate: "Activate",
    close: "Quit",
    rename: "Rename",
    remark: "Remark",
    remove: "Delete",
    rebuild: "Rebuild",
    startedAt: "started at {time}",
    launchNew: "Launch New Instance",
    launching: "Launching…",
    macModel: "macOS · copy model",
    winModel: "Windows · native multi-instance",

    winEmptyTitle: "No instances yet",
    winEmptySub: "Click \"Launch New Instance\" above to open another WeChat and sign in with a different account",
    instancesLabel: "Instances",
    instance: "Instance",
    instancesRunning: "{n} instance(s) running",
    stopped: "Closed",
    unbound: "Unlinked",
    launchSlot: "Launch",
    adopt: "Save as Instance",

    cancel: "Cancel",
    confirm: "Confirm",
    createTitle: "Create Copy",
    createHint:
      "Clones the main app and re-signs it into an isolated copy. The name appears in Launchpad / Dock.",
    instanceCapHint: "{name} supports at most {max} concurrent instances (main app + {copies} {unit}); more are not supported yet",
    wechatCapHint: "Windows WeChat allows at most {max} accounts signed in on this device (WeChat limitation)",
    createPlaceholder: "Enter a name, e.g. Work",
    renameTitle: "Rename \"{name}\"",
    renameHint: "The name shows in Finder / Launchpad / Dock; account data is not affected",
    aliasTitle: "Set Main App Remark",
    aliasHint: "The remark is shown in this tool only and never modifies WeChat",
    renameInstanceTitle: "Rename Instance",
    slotNameHint: "Shown in this tool only; kept after WeChat closes",
    save: "Save",
    deleteSlotTitle: "Delete instance \"{name}\"",
    deleteSlotHint: "Removes only the record in this tool; WeChat and account data are untouched",
    deleteTitle: "Delete \"{name}\"",
    deleteHint:
      "The copy app moves to Trash (recoverable). Account data stays in its isolated container and is not lost.",
    rebuildTitle: "Rebuild \"{name}\"",
    rebuildHint: "Re-clones the current WeChat version. Name and account data are fully kept — no re-login.",
    deleting: "Deleting…",
    creating: "Creating…",
    rebuilding: "Rebuilding…",
    saving: "Saving…",
    defaultCopyName: "Copy {n}",

    progressTitle: "Creating \"{name}\"",
    progressHint: "Cloning and re-signing usually takes about 10 seconds. Please keep the app open.",
    stepClone: "Clone main app (APFS)",
    stepBundle: "Modify Bundle ID",
    stepSign: "Re-sign copy",
    stepPatch: "Patch & block updaters",
    stepSignInfo: "Rewrite signing info",
    stepResign: "Layered re-sign",
    stepDone: "Done",

    rebuildAllTitle: "Rebuilding outdated copies",
    rebuildAllProgress: "Rebuilding \"{label}\" ({done}/{total})",
    rebuildAllFinishing: "Finishing…",

    remarkPlaceholder: "Enter a remark, e.g. Main",

    groupGeneral: "General",
    groupAbout: "About",
    wechatPath: "WeChat Path",
    copyLocation: "Copy Location",
    copyLocationVal: "/Applications (falls back to ~/Applications when not writable)",
    detectMethod: "Detection",
    detectMethodVal: "Registry (Software\\Tencent\\Weixin), falls back to default install dir",
    dataLocation: "Data Location",
    dataLocationVal:
      "WeChat install directory. Instances share the native app and log in independently, no copy files.",
    language: "Language",
    theme: "Theme",
    themeSystem: "Follow System",
    themeLight: "Light",
    themeDark: "Dark",
    version: "Version",
    versionSuffixMac: " (macOS copy management)",
    versionSuffixWin: " (Windows multi-instance)",
    github: "GitHub",
    starsOnGitHub: "Stars on GitHub",
    website: "Website",
    statementVal:
      "Open-source tool. Never modifies WeChat, no injection, no network protocol access; Unofficial third-party tool, not affiliated with Tencent. Please follow the WeChat user agreement.",
    statementWinVal:
      "Open-source tool. Suspends the process and closes the single-instance mutex handle. Never modifies WeChat, no injection, no network protocol access; Unofficial third-party tool, not affiliated with Tencent. Please follow the WeChat user agreement.",
    disclaimer: "Disclaimer",
    openProjectPage: "Open Project Page",
    checkUpdate: "Check for Updates",
    upToDate: "Up to date",
    updateAvailable: "New version v{version} available",
    updateDownload: "Download",
    checking: "Checking…",
    checkFailed: "Check failed (network unavailable)",

    donateTitle: "Support the Author",
    donateSub: "If this tool has helped you, consider buying the author a coffee~",
    donateWechat: "WeChat Pay",
    donateAlipay: "Alipay",
    donateAfdian: "Afdian · sponsor monthly or any amount",

    updateBanner: "VXMOpen v{version} is available",
    updateInstallNow: "Install Now",
    updatePreparing: "Preparing update…",
    updateDownloading: "Downloading update… {percent}%",
    updateDownloadingUnknown: "Downloading update…",
    updateInstalling: "Installing update, restarting soon",

    // Remote compatibility manifest (v1.3): fallback copy when manifest has no message
    remoteDegraded: "WeChat compatibility degraded: known issues on this version, features remain usable",
    remoteBroken: "This WeChat version is incompatible with the multi-instance mechanism. Creating new instances is paused; existing ones are unaffected",
    remoteDisabled: "Multi-instance is temporarily unavailable; actions are hidden. Running instances can still be activated or closed",
    remoteStatusKey: "Compatibility Status",
    remoteSourceFresh: "Synced from remote manifest",
    remoteSourceCache: "Cached from {date}",
    remoteSourceDefault: "Not synced yet; using built-in defaults",
    remoteStale: "Cache older than 7 days; refresh when online",

    copyCreated: "Copy \"{name}\" created",
    rebuilt: "Copy rebuilt to the new version, no re-login needed",
    rebuiltAll: "Rebuilt {n} copies",
    opFailed: "Operation failed",
    winNoCopy: "Copy operations are not supported on Windows",

    // Star prompt (v1.7): shown once per version; direct star via local gh CLI, or fall back to browser
    starPrompt: "Enjoying VXMOpen? Star us on GitHub",
    starAction: "Star on GitHub",
    starThanks: "Thanks for your support!",

    consentTitle: "Notice & Risk Acknowledgement",
    consentRisk:
      "WeChat's official notice (2026-12-03) explicitly lists multi-instance account use as a prohibited behavior and runs targeted enforcement via technical detection. Using this tool may trigger risk control and result in account restrictions or bans, entirely at your own risk.",
    consentNature:
      "This tool is an independent open-source project, not affiliated with Tencent / WeChat. It never modifies WeChat itself, performs no injection, and never touches login credentials or chat data.",
    consentUsage:
      "Do not use this tool for group control, bulk marketing, harassment or any other prohibited purposes. Comply with local laws and the WeChat user agreement.",
    consentMore: "Read the full disclaimer",
    consentAccept: "I acknowledge and agree",
    consentGroupLark: "Feishu multi-instance (pilot)",
    consentRiskLark:
      "Feishu multi-instance is an unofficial third-party solution: the Feishu platform rules prohibit unauthorized third-party tools. Evaluate compliance and account risks yourself. This tool does not touch the installed Feishu app itself; created copies are patched (data-directory name, updater disabled) and re-signed, and require re-login.",
  },
} as const;

export type MessageKey = keyof (typeof messages)["zh"];

/** 翻译：t("outdatedWarning", { n: 3 })；参数替换 {name} 占位符 */
export function t(key: MessageKey, params?: Record<string, string | number>): string {
  const dict = messages[locale.value] as Record<MessageKey, string>;
  let text = dict[key] ?? key;
  if (params) {
    for (const [k, v] of Object.entries(params)) {
      text = text.replaceAll(`{${k}}`, String(v));
    }
  }
  return text;
}
