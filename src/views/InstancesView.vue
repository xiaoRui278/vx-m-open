<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from "vue";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useAppStore } from "../stores/appStore";
import * as api from "../api";
import { icons } from "../icons";
import { locale, t } from "../i18n";
import type { LaunchTarget } from "../types";
import logo from "../assets/logo.png";

import { isWindows as sharedIsWindows } from "../platform";

const store = useAppStore();

// 平台分支：Windows 走"本体多开"模型（无副本操作），macOS 走副本模型
const isWindows = sharedIsWindows;

// ================= 远程兼容清单门控（Spec：2026-11-23-v1.3-remote-manifest-spec.md F1/F3） =================
// broken/disabled 禁新建；disabled 禁全部常规操作但保留已运行实例的激活/关闭
const remoteStatus = computed(() => store.activeStatus);
const createBlocked = computed(() => ["broken", "disabled"].includes(remoteStatus.value.status));
const opsBlocked = computed(() => remoteStatus.value.status === "disabled");
// 组合门控：门控规则 = Task 2 审查定案（能力开关 && 远程状态门控，平台 template 差异保留在各 v-if 原有前提里）；computed 收口 = Task 8 审查
const canShowCreate = computed(() => !createBlocked.value && store.caps.canCreate);
// 实例数上限（清单 maxInstances 优先、lark.json 本地默认兜底，Task 9 + 本地默认修订）：
// 仅 ElectronPatch 类 profile（判定口径与 copySteps 进度标签一致：activeProfileId === "lark"）；
// 副本数 ≥ max-1 → 禁新建 + 提示。前端禁用只是 UX，后端 generate_copy 同口径强制（双保险）；
// 离线/从未同步清单也能达限（本地默认生效）；微信（远程/本地均未声明）恒 false 零变化
const createCapReached = computed(() => {
  if (store.activeProfileId !== "lark") return false;
  const max = store.activeMaxInstances;
  if (max === null) return false;
  return store.targets.filter((x: LaunchTarget) => !x.isMain).length >= Math.max(max - 1, 0);
});
const capHint = computed(() =>
  createCapReached.value
    ? t("instanceCapHint", {
        name: store.activeProfileName,
        max: store.activeMaxInstances ?? 0,
        copies: Math.max((store.activeMaxInstances ?? 1) - 1, 0),
        unit: (store.activeMaxInstances ?? 1) - 1 === 1 ? "copy" : "copies",
      })
    : "",
);
const canShowRebuild = computed(() => !opsBlocked.value && store.caps.canRebuild);
const canShowDelete = computed(() => !opsBlocked.value && store.caps.canDelete);
const remoteBannerKind = computed(() => (remoteStatus.value.status === "degraded" ? "warn" : "danger"));
const remoteBannerText = computed(() => {
  const s = remoteStatus.value;
  if (s.status === "ok") return "";
  const msg = s.message?.[locale.value];
  return (
    msg ||
    t(s.status === "degraded" ? "remoteDegraded" : s.status === "broken" ? "remoteBroken" : "remoteDisabled")
  );
});

// ================= 弹框（创建 / 改名 / 删除 / 重建确认） =================
const showModal = ref(false);
const modalMode = ref<"create" | "rename" | "slot-rename" | "slot-delete" | "delete" | "rebuild" | "rebuildall" | "launch-new">("create");
const renameTarget = ref<LaunchTarget | null>(null);
const confirmTarget = ref<LaunchTarget | null>(null);
const isMainRename = ref(false);
const nameInput = ref("");
const submitting = ref(false);

const isConfirmMode = computed(
  () => modalMode.value === "delete" || modalMode.value === "slot-delete" || modalMode.value === "rebuild" || modalMode.value === "rebuildall",
);

const modalTitle = computed(() => {
  switch (modalMode.value) {
    case "create":
      return t("createTitle");
    case "rebuildall":
      return t("rebuildAllTitle");
    case "delete":
      return t("deleteTitle", { name: confirmTarget.value?.label ?? "" });
    case "rebuild":
      return t("rebuildTitle", { name: confirmTarget.value?.label ?? "" });
    case "slot-rename":
      return t("renameInstanceTitle");
    case "slot-delete":
      return t("deleteSlotTitle", { name: slotLabel(confirmTarget.value) });
    case "launch-new":
      return t("launchNew");
    default:
      return isMainRename.value ? t("aliasTitle") : t("renameTitle", { name: renameTarget.value?.label ?? "" });
  }
});

const modalHint = computed(() => {
  switch (modalMode.value) {
    case "create":
      return t("createHint");
    case "rebuildall":
      return t("rebuildHint");
    case "delete":
      return t("deleteHint");
    case "rebuild":
      return t("rebuildHint");
    case "slot-rename":
    case "launch-new":
      return t("slotNameHint");
    case "slot-delete":
      return t("deleteSlotHint");
    default:
      return isMainRename.value ? t("aliasHint") : t("renameHint");
  }
});

const busyLabel = computed(() => {
  switch (modalMode.value) {
    case "create":
      return t("creating");
    case "delete":
    case "slot-delete":
      return t("deleting");
    case "rebuild":
    case "rebuildall":
      return t("rebuilding");
    case "launch-new":
      return t("launching");
    default:
      return t("saving");
  }
});

const confirmLabel = computed(() => {
  switch (modalMode.value) {
    case "create":
      return t("createCopy");
    case "rebuildall":
      return t("rebuildAll");
    case "delete":
      return t("remove");
    case "rebuild":
      return t("rebuild");
    case "rename":
    case "slot-rename":
      return t("save");
    case "slot-delete":
      return t("remove");
    case "launch-new":
      return t("launchNew");
    default:
      return t("save");
  }
});

function openCreate() {
  // 默认名：跳过已占用的「副本 N」
  const used = new Set(store.targets.map((x: LaunchTarget) => x.label));
  let i = 2;
  while (used.has(t("defaultCopyName", { n: i })) || used.has(`副本 ${i}`) || used.has(`副本${i}`)) i++;
  modalMode.value = "create";
  renameTarget.value = null;
  confirmTarget.value = null;
  isMainRename.value = false;
  nameInput.value = t("defaultCopyName", { n: i });
  showModal.value = true;
}

function openRename(x: LaunchTarget) {
  modalMode.value = "rename";
  renameTarget.value = x;
  confirmTarget.value = null;
  isMainRename.value = x.isMain;
  nameInput.value = x.label;
  showModal.value = true;
}

/** 打开实例重命名弹框（运行中 / 已关闭均可，关闭后名字仍保留） */
function openSlotRename(x: LaunchTarget) {
  modalMode.value = "slot-rename";
  renameTarget.value = x;
  confirmTarget.value = null;
  isMainRename.value = false;
  nameInput.value = x.label;
  showModal.value = true;
}

/** 删除已关闭槽位确认（只删本工具记录） */
function openSlotDelete(x: LaunchTarget) {
  modalMode.value = "slot-delete";
  renameTarget.value = null;
  confirmTarget.value = x;
  isMainRename.value = false;
  showModal.value = true;
}

/** 打开 Windows「启动新实例」弹框：先填备注（可留空）再启动 */
function openLaunchNew() {
  if (!mainTarget.value) return;
  modalMode.value = "launch-new";
  renameTarget.value = null;
  confirmTarget.value = null;
  isMainRename.value = false;
  nameInput.value = "";
  showModal.value = true;
}

function openConfirm(mode: "delete" | "rebuild", x: LaunchTarget) {
  modalMode.value = mode;
  renameTarget.value = null;
  confirmTarget.value = x;
  isMainRename.value = false;
  showModal.value = true;
}

function openRebuildAll() {
  modalMode.value = "rebuildall";
  renameTarget.value = null;
  confirmTarget.value = null;
  isMainRename.value = false;
  showModal.value = true;
}

async function confirmModal() {
  if (submitting.value) return;
  if (!isConfirmMode.value) {
    const name = nameInput.value.trim();
    if (!name) return;
  }
  submitting.value = true;
  try {
    if (modalMode.value === "rebuildall") {
      showModal.value = false;
      await runRebuildAll();
      return;
    }
    if (modalMode.value === "launch-new") {
      const path = mainTarget.value?.path ?? "";
      showModal.value = false;
      await runLaunchNew(path, nameInput.value);
      return;
    }
    if (isConfirmMode.value && confirmTarget.value) {
      if (modalMode.value === "delete") {
        await store.deleteCopy(confirmTarget.value.path);
      } else if (modalMode.value === "slot-delete") {
        await store.deleteInstanceSlot(confirmTarget.value.slotId as string);
      } else {
        await store.rebuildCopy(confirmTarget.value.path);
      }
    } else {
      const name = nameInput.value.trim();
      if (!name) return;
      if (modalMode.value === "create") {
        showModal.value = false;
        await runCreateProgress(name);
        return;
      } else if (modalMode.value === "slot-rename" && renameTarget.value?.slotId) {
        await store.renameInstanceSlot(renameTarget.value.slotId, name);
      } else if (isMainRename.value) {
        await store.setMainAlias(name);
      } else if (renameTarget.value) {
        await store.renameCopy(renameTarget.value.path, name);
      }
    }
    showModal.value = false;
  } finally {
    submitting.value = false;
  }
}

// ================= 创建进度弹框（后端分步事件驱动） =================
const progressOpen = ref(false);
const progressName = ref("");
const progressStep = ref(0);
const progressFailed = ref(false);

// 标签表按发起时激活 profile 的策略分档（Task 3 审查定案）：
// copy-progress payload 无 strategy 字段，前端按 profileId 判定——
// lark（ElectronPatch）4 步：复制/补丁封堵/改写签名信息/逐层重签；其他 3 步：复制/Bundle ID/签名
const stepKeys = computed(() =>
  store.activeProfileId === "lark"
    ? [t("stepClone"), t("stepPatch"), t("stepSignInfo"), t("stepResign"), t("stepDone")]
    : [t("stepClone"), t("stepBundle"), t("stepSign"), t("stepDone")],
);

const progressRatio = computed(() =>
  Math.min(progressStep.value, stepKeys.value.length) / stepKeys.value.length,
);

async function runCreateProgress(name: string) {
  progressName.value = name;
  progressStep.value = 0;
  progressFailed.value = false;
  progressOpen.value = true;
  try {
    await api.generateCopy(store.activeProfileId, name);
    // 后端 emit 到最后一步（微信 3 / ElectronPatch 4），这里推进到「完成」档
    progressStep.value = stepKeys.value.length;
    store.recordOp(); // 创建副本不计入 runLong，成功后补计数（Star 提醒触发用）
    await store.refreshAll();
    store.showMessage(t("copyCreated", { name }), "info");
    await new Promise((r) => setTimeout(r, 450));
  } catch (e) {
    progressFailed.value = true;
    store.showMessage(String(e), "error");
    await new Promise((r) => setTimeout(r, 900));
  } finally {
    progressOpen.value = false;
  }
}

// ================= 全部重建进度弹框 =================
const rebuildAllOpen = ref(false);
const rebuildAllDone = ref(0);
const rebuildAllTotal = ref(0);
const rebuildAllLabel = ref("");

const rebuildAllRatio = computed(() =>
  rebuildAllTotal.value ? rebuildAllDone.value / rebuildAllTotal.value : 0,
);

async function runRebuildAll() {
  rebuildAllOpen.value = true;
  rebuildAllDone.value = 0;
  try {
    // total 从第一个事件获取（命令内部过滤落后副本）
    await api.rebuildAll(store.activeProfileId);
    store.recordOp(); // 全部重建不走 runLong，成功后补计数（Star 提醒触发用）
    await store.refreshAll();
  } catch (e) {
    store.showMessage(String(e), "error");
  } finally {
    rebuildAllOpen.value = false;
  }
}

/** 启动新实例：名字可留空（自动命名“实例 N”），后端建槽位并绑定进程 */
async function runLaunchNew(path: string, name: string) {
  await store.launch(path, undefined, name.trim());
}

// ================= 事件监听 =================
let unlisteners: UnlistenFn[] = [];

/** Esc 关闭通用弹框（进度弹框不响应，防误触） */
function onKeydown(e: KeyboardEvent) {
  if (e.key === "Escape" && showModal.value) showModal.value = false;
}

onMounted(() => {
  // 浏览器预览（非 Tauri）没有事件系统，静默跳过
  try {
    void listen<{ step: number; name: string }>("copy-progress", (e) => {
      if (progressOpen.value) progressStep.value = e.payload.step;
    }).then((u) => unlisteners.push(u));

    void listen<{ done: number; total: number; label: string }>(
      "rebuild-all-progress",
      (e) => {
        rebuildAllTotal.value = e.payload.total;
        rebuildAllDone.value = e.payload.done;
        rebuildAllLabel.value = e.payload.label;
      },
    ).then((u) => unlisteners.push(u));
  } catch {
    /* 预览环境 */
  }

  window.addEventListener("keydown", onKeydown);
});

onUnmounted(() => {
  unlisteners.forEach((u) => u());
  unlisteners = [];
  window.removeEventListener("keydown", onKeydown);
});

// ================= 列表渲染辅助 =================
/** 主程序无备注时 label 为后端标记值（profile 英文名），按界面语言映射；备注名原样显示 */
function displayName(x: LaunchTarget): string {
  const p = store.activeProfile;
  if (x.isMain && p && x.label === p.nameEn) {
    return locale.value === "en" ? p.nameEn : p.nameZh;
  }
  return x.label;
}

/** 槽位显示名：自定义名优先，否则“实例 N”；无槽位返回未关联文案 */
function slotLabel(x: LaunchTarget | null): string {
  if (!x) return "";
  if (x.label) return x.label;
  return x.slotNumber ? `${t("instance")} ${x.slotNumber}` : t("unbound");
}

function instanceLabel(x: LaunchTarget): string {
  if (x.slotId) return slotLabel(x);
  return x.running ? t("unbound") : "";
}

function closeTarget(x: LaunchTarget) {
  if (x.pid != null && x.startedAt != null) void store.terminate(x.pid, x.startedAt);
}

const outdatedCount = computed(
  () => store.targets.filter((x: LaunchTarget) => x.outdated).length,
);

const mainTarget = computed(() => store.targets.find((x: LaunchTarget) => x.isMain));
const winInstances = computed(() => store.targets.filter((x: LaunchTarget) => !x.isMain));

// Windows 微信实例数上限（manifest maxInstances 对象形态 {"windows":4}，Task 10）：
// 主程序卡 instanceCount = 当前运行实例总数（windows.rs merge_targets：主卡计数含
// 槽位绑定与未关联进程，非主卡各计 1）；运行数 ≥ max → 禁用「启动新实例」+ 提示条。
// 前端禁用只是 UX，后端 launch_instance 启动前同口径强制（双保险）；macOS 无此限制
// （activeMaxInstances 对象形态缺 macos 键 = null）恒 false 零变化
const winRunningCount = computed(() => mainTarget.value?.instanceCount ?? 0);
const winCapReached = computed(() => {
  if (!isWindows || store.activeProfileId !== "wechat") return false;
  const max = store.activeMaxInstances;
  if (max === null) return false;
  return winRunningCount.value >= max;
});
const wechatCapHint = computed(() =>
  winCapReached.value ? t("wechatCapHint", { max: store.activeMaxInstances ?? 0 }) : "",
);

const startTime = (sec: number | null) =>
  sec
    ? new Date(sec * 1000).toLocaleTimeString(localeTimeTag(), {
        hour: "2-digit",
        minute: "2-digit",
      })
    : "";

function localeTimeTag() {
  return localStorage.getItem("vxm.locale") === "en" ? "en-US" : "zh-CN";
}

const anyDialogOpen = computed(
  () => showModal.value || progressOpen.value || rebuildAllOpen.value,
);

// ================= 平台不支持态（v1.7） =================
// 激活 profile 未声明当前平台：引导块替代检测卡，实例列表区隐藏（不发实例数据请求）
const activeSupported = computed(() => store.activeSupported);
</script>

<template>
  <!-- 页头 -->
  <header class="page-head">
    <div class="head-fill">
      <h1 class="page-title">{{ t("instancesTitle") }}</h1>
      <p class="page-sub">{{ t(isWindows ? "instancesSubWin" : "instancesSubMac", { name: store.activeProfileName }) }}</p>
    </div>
    <button v-if="!isWindows && canShowCreate" class="btn primary lg" :disabled="store.busy || anyDialogOpen || createCapReached" @click="openCreate">
      <span aria-hidden="true" v-html="icons.plus"></span>
      {{ t("createCopy") }}
    </button>
  </header>

  <!-- 应用切换器（design.md 结构章：app-tabs）；不可用应用 tab 置灰仍可点 → 引导态 -->
  <nav v-if="store.visibleProfiles.length > 1" class="app-tabs" :aria-label="t('instancesTitle')">
    <button
      v-for="p in store.visibleProfiles"
      :key="p.profileId"
      class="app-tab"
      :class="{ active: p.profileId === store.activeProfileId, unsupported: !p.availableOnCurrentPlatform }"
      :data-profile-id="p.profileId"
      :aria-current="p.profileId === store.activeProfileId ? 'page' : undefined"
      :disabled="store.busy || anyDialogOpen"
      @click="store.switchProfile(p.profileId)"
    >
      {{ locale === "en" ? p.nameEn : p.nameZh }}
    </button>
  </nav>

  <div class="content">
    <!-- 平台不支持态：引导块替代检测卡，下方实例区整体隐藏 -->
    <div v-if="!activeSupported" class="notice-strip" data-kind="warn">
      <span aria-hidden="true" v-html="icons.warn"></span>
      <span class="head-fill">{{ t("profileUnsupported", { name: store.activeProfileName }) }}</span>
    </div>

    <template v-else>
    <!-- 环境检测条 -->
    <div class="env-strip">
      <span class="env-icon" aria-hidden="true">
        <span v-if="store.info?.installed" v-html="icons.check"></span>
        <span v-else v-html="icons.alert"></span>
      </span>
      <div class="env-body">
        <div class="env-title">
          <template v-if="store.info?.installed">
            {{ t("appInstalled", { name: store.activeProfileName }) }}<span v-if="store.info.version" class="ver-chip">v{{ store.info.version }}</span>
          </template>
          <template v-else>{{ t("appMissing", { name: store.activeProfileName }) }}</template>
        </div>
        <div class="env-path">
          <span v-if="store.info?.path" class="path-text">{{ store.info.path }}</span>
          <span v-else class="path-text">{{ t(isWindows ? "appMissingWinHint" : "appMissingMacHint", { name: store.activeProfileName }) }}</span>
        </div>
      </div>
    </div>

    <!-- 远程兼容清单横幅（degraded=警示色；broken/disabled=危险色） -->
    <div v-if="remoteBannerText" class="notice-strip" :data-kind="remoteBannerKind">
      <span aria-hidden="true" v-html="icons.warn"></span>
      <span class="head-fill">{{ remoteBannerText }}</span>
    </div>

    <!-- 版本落后警示（macOS 副本模型）；disabled 时重建入口一并隐藏 -->
    <div v-if="!isWindows && outdatedCount" class="warn-strip">
      <span aria-hidden="true" v-html="icons.warn"></span>
      <span class="head-fill">{{ t("outdatedWarning", { n: outdatedCount, name: store.activeProfileName }) }}</span>
      <button v-if="canShowRebuild" class="btn" :disabled="store.busy || anyDialogOpen" @click="openRebuildAll">
        {{ t("rebuildAll") }}
      </button>
    </div>

    <!-- 实例数达限提示（manifest maxInstances；仅 macOS 副本模型 / Windows 微信可达限） -->
    <div v-if="capHint || wechatCapHint" class="notice-strip" data-kind="warn">
      <span aria-hidden="true" v-html="icons.warn"></span>
      <span class="head-fill">{{ capHint || wechatCapHint }}</span>
    </div>

    <div v-if="store.busy && store.busyText && store.updateProgress === null" class="busy-line">
      <span class="spinner"></span>{{ store.busyText }}
    </div>

    <!-- ========== macOS：副本卡片列表 ========== -->
    <template v-if="!isWindows">
      <div v-if="store.targets.length">
        <h2 class="section-label">{{ t("copiesLabel") }}（{{ store.targets.length }}）</h2>
        <article
          v-for="x in store.targets"
          :key="x.path"
          class="instance"
          :data-state="x.running ? 'running' : x.outdated ? 'outdated' : 'stopped'"
        >
          <div class="avatar" :class="{ main: x.isMain }" aria-hidden="true">{{ displayName(x).slice(0, 1) }}</div>
          <div class="ident">
            <div class="ident-name-line">
              <span class="state-dot" aria-hidden="true"></span>
              <span class="ident-name">{{ displayName(x) }}</span>
              <span class="tag" :class="x.isMain ? 'main' : 'copy'">{{ x.isMain ? t("main") : t("copy") }}</span>
            </div>
            <div class="ident-path"><span class="path-text">{{ x.path }}</span></div>
            <div v-if="x.isMain" class="meta-line">{{ t("macModel") }}</div>
            <div v-if="x.running || (!x.running && x.outdated)" class="meta-line">
              <template v-if="x.running">
                <span v-if="x.pid">PID {{ x.pid }}</span>
                <span v-if="x.pid && x.startedAt" class="sep">·</span>
                <span v-if="x.startedAt">{{ t("startedAt", { time: startTime(x.startedAt) }) }}</span>
              </template>
              <template v-else>{{ t("outdatedHint", { name: store.activeProfileName }) }}</template>
            </div>
          </div>
          <div class="actions">
            <template v-if="!x.running">
              <button v-if="!opsBlocked" class="btn primary sm" :disabled="store.busy || anyDialogOpen" @click="store.launch(x.path)">
                <span aria-hidden="true" v-html="icons.play"></span>{{ t("launch") }}
              </button>
            </template>
            <template v-else>
              <button class="btn sm" :disabled="store.busy || anyDialogOpen" @click="store.activate(x.path, x.pid, x.startedAt)">
                <span aria-hidden="true" v-html="icons.target"></span>{{ t("activate") }}
              </button>
              <button class="btn danger sm" :disabled="store.busy || anyDialogOpen" @click="closeTarget(x)">
                <span aria-hidden="true" v-html="icons.power"></span>{{ t("close") }}
              </button>
            </template>
            <template v-if="!x.isMain">
              <button v-if="x.outdated && canShowRebuild" class="btn sm" :disabled="store.busy || anyDialogOpen" @click="openConfirm('rebuild', x)">
                <span aria-hidden="true" v-html="icons.refresh"></span>{{ t("rebuild") }}
              </button>
              <button v-if="!opsBlocked" class="btn sm" :disabled="store.busy || anyDialogOpen" @click="openRename(x)">
                <span aria-hidden="true" v-html="icons.pencil"></span>{{ t("rename") }}
              </button>
              <button v-if="canShowDelete" class="btn danger sm" :disabled="store.busy || anyDialogOpen" @click="openConfirm('delete', x)">
                <span aria-hidden="true" v-html="icons.trash"></span>{{ t("remove") }}
              </button>
            </template>
            <template v-else>
              <button v-if="!opsBlocked" class="btn sm" :disabled="store.busy || anyDialogOpen" @click="openRename(x)">
                <span aria-hidden="true" v-html="icons.pencil"></span>{{ t("remark") }}
              </button>
            </template>
          </div>
        </article>
      </div>
      <div v-else class="empty">
        <img class="empty-logo" :src="logo" alt="">
        <div class="empty-title">{{ t("emptyTitle") }}</div>
        <p class="empty-sub">{{ t("emptySub", { name: store.activeProfileName }) }}</p>
        <button v-if="canShowCreate" class="btn primary" :disabled="store.busy || anyDialogOpen || createCapReached" @click="openCreate">
          {{ t("createCopy") }}
        </button>
      </div>
    </template>

    <!-- ========== Windows：主程序大卡 + 运行实例行 ========== -->
    <template v-else>
      <h2 class="section-label">{{ t("main") }}</h2>
      <div v-if="mainTarget" class="instance" :data-state="mainTarget.running ? 'running' : 'stopped'">
        <div class="avatar main" aria-hidden="true" v-html="icons.wechat"></div>
        <div class="ident">
          <div class="ident-name-line">
            <span class="state-dot" aria-hidden="true"></span>
            <span class="ident-name">{{ displayName(mainTarget) }}</span>
            <span class="tag main">{{ t("main") }}</span>
          </div>
          <div class="ident-path"><span class="path-text">{{ mainTarget.path }}</span></div>
          <div class="meta-line">
            {{ t("winModel") }}
            <template v-if="mainTarget.running"> · {{ t("instancesRunning", { n: mainTarget.instanceCount }) }}</template>
          </div>
        </div>
        <div class="actions">
          <button v-if="canShowCreate" class="btn primary lg" :disabled="store.busy || anyDialogOpen || winCapReached" @click="openLaunchNew">
            <span v-if="store.busy" class="spinner"></span>
            <span v-else aria-hidden="true" v-html="icons.play"></span>
            {{ store.busy ? t("launching") : t("launchNew") }}
          </button>
        </div>
      </div>

      <template v-if="winInstances.length">
        <h2 class="section-label" style="margin-top: 18px">
          {{ t("instancesLabel") }}（{{ winInstances.length }}）
        </h2>
        <article
          v-for="x in winInstances"
          :key="x.slotId ?? `pid-${x.pid}`"
          class="instance-row"
          :data-state="x.running ? 'running' : 'stopped'"
        >
          <div class="instance-badge" aria-hidden="true">{{ x.slotNumber ?? "—" }}</div>
          <div class="row-fill">
            <div class="instance-name-line">
              <span class="state-dot" aria-hidden="true"></span>
              <span class="instance-name">{{ instanceLabel(x) }}</span>
              <span v-if="!x.running" class="tag copy">{{ t("stopped") }}</span>
            </div>
            <div class="instance-meta">
              <span v-if="x.pid" class="meta-pid">PID {{ x.pid }}</span>
              <span v-if="x.pid && x.startedAt" class="dot-sep">·</span>
              <span v-if="x.startedAt">{{ t("startedAt", { time: startTime(x.startedAt) }) }}</span>
            </div>
          </div>
          <div class="actions">
            <template v-if="x.running">
              <button v-if="x.slotId && !opsBlocked" class="btn sm" :disabled="store.busy || anyDialogOpen" @click="openSlotRename(x)">
                <span aria-hidden="true" v-html="icons.pencil"></span>{{ t("rename") }}
              </button>
              <button v-if="!x.slotId" class="btn sm" :disabled="store.busy || anyDialogOpen" @click="store.adoptInstance(x.pid as number, x.startedAt as number)">
                <span aria-hidden="true" v-html="icons.target"></span>{{ t("adopt") }}
              </button>
              <button class="btn sm" :disabled="store.busy || anyDialogOpen" @click="store.activate(x.path, x.pid, x.startedAt)">
                <span aria-hidden="true" v-html="icons.target"></span>{{ t("activate") }}
              </button>
              <button class="btn danger sm" :disabled="store.busy || anyDialogOpen" @click="closeTarget(x)">
                <span aria-hidden="true" v-html="icons.power"></span>{{ t("close") }}
              </button>
            </template>
            <template v-else>
              <button class="btn primary sm" :disabled="store.busy || anyDialogOpen" @click="store.launch(x.path, x.slotId ?? undefined)">
                <span aria-hidden="true" v-html="icons.play"></span>{{ t("launchSlot") }}
              </button>
              <button class="btn sm" :disabled="store.busy || anyDialogOpen" @click="openSlotRename(x)">
                <span aria-hidden="true" v-html="icons.pencil"></span>{{ t("rename") }}
              </button>
              <button class="btn danger sm" :disabled="store.busy || anyDialogOpen" @click="openSlotDelete(x)">
                <span aria-hidden="true" v-html="icons.power"></span>{{ t("remove") }}
              </button>
            </template>
          </div>
        </article>
      </template>
      <div v-else class="empty">
        <img class="empty-logo" :src="logo" alt="">
        <div class="empty-title">{{ t("winEmptyTitle") }}</div>
        <p class="empty-sub">{{ t("winEmptySub") }}</p>
        <button v-if="canShowCreate" class="btn primary" :disabled="store.busy || anyDialogOpen || winCapReached" @click="openLaunchNew">
          {{ t("launchNew") }}
        </button>
      </div>
    </template>
    </template>
  </div>

  <!-- 通用弹框（改名 / 删除确认 / 重建确认 / 全部重建确认）；点空白不关闭，防误触，Esc 可关 -->
  <div v-if="showModal" class="overlay">
    <div class="dialog" :class="{ 'danger-dialog': modalMode === 'delete' || modalMode === 'slot-delete' }">
      <div v-if="modalMode === 'delete' || modalMode === 'slot-delete' || modalMode === 'rebuild' || modalMode === 'rebuildall'" class="dialog-badge" aria-hidden="true" v-html="icons.alert"></div>
      <h3 class="dialog-title">{{ modalTitle }}</h3>
      <p class="dialog-hint">{{ modalHint }}</p>
      <input
        v-if="!isConfirmMode"
        v-model="nameInput"
        class="dialog-input"
        maxlength="36"
        :disabled="submitting"
        :placeholder="modalMode === 'launch-new' || isMainRename || modalMode === 'slot-rename' ? t('remarkPlaceholder') : t('createPlaceholder')"
        @keyup.enter="confirmModal"
      />
      <div class="dialog-actions">
        <button class="btn" :disabled="submitting" @click="showModal = false">{{ t("cancel") }}</button>
        <button
          class="btn"
          :class="modalMode === 'delete' || modalMode === 'slot-delete' ? 'danger-solid' : 'primary'"
          :disabled="submitting || (!isConfirmMode && modalMode !== 'launch-new' && !nameInput.trim())"
          @click="confirmModal"
        >
          <span v-if="submitting" class="spinner"></span>
          {{ submitting ? busyLabel : confirmLabel }}
        </button>
      </div>
    </div>
  </div>

  <!-- 创建进度弹框（不可关闭） -->
  <div v-if="progressOpen" class="overlay">
    <div class="dialog progress-dialog" role="dialog" aria-modal="true">
      <h3 class="dialog-title">{{ t("progressTitle", { name: progressName }) }}</h3>
      <p class="dialog-hint">{{ t("progressHint") }}</p>
      <div class="progress-track">
        <div class="progress-bar" :style="{ transform: `scaleX(${progressFailed ? 1 : Math.max(progressRatio, 0.06)})` }"></div>
      </div>
      <ul class="steps">
        <li
          v-for="(label, i) in stepKeys"
          :key="label"
          :class="{ done: !progressFailed && progressStep > i, active: !progressFailed && progressStep === i }"
        >
          {{ label }}
        </li>
      </ul>
    </div>
  </div>

  <!-- 全部重建进度弹框（不可关闭） -->
  <div v-if="rebuildAllOpen" class="overlay">
    <div class="dialog progress-dialog" role="dialog" aria-modal="true">
      <h3 class="dialog-title">{{ t("rebuildAllTitle") }}</h3>
      <p class="dialog-hint">
        {{ rebuildAllTotal ? t("rebuildAllProgress", { label: rebuildAllLabel, done: rebuildAllDone, total: rebuildAllTotal }) : t("rebuildAllFinishing") }}
      </p>
      <div class="progress-track">
        <div class="progress-bar" :style="{ transform: `scaleX(${Math.max(rebuildAllRatio, 0.04)})` }"></div>
      </div>
    </div>
  </div>
</template>
