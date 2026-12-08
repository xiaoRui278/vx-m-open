<script setup lang="ts">
/**
 * dev-only 示例应用 Profile 分组（Task 8b）。
 *
 * 本组件仅经 InstancesView 中 `import.meta.env.DEV ? defineAsyncComponent(...) : null`
 * 的静态门控动态导入：release 构建下该分支被编译器剔除，组件 chunk 不进产物——
 * 不发 IPC 请求、不渲染。只渲染验证「双 profile 分组正确、互不串扰」所需最小面：
 * 列表行（名称/运行状态）+ 启动/激活/关闭按钮；所有操作显式传 profileId "sample"。
 */
import { computed, onMounted, onUnmounted, ref } from "vue";
import * as api from "../api";
import { useAppStore } from "../stores/appStore";
import { icons } from "../icons";
import { locale, t } from "../i18n";
import type { LaunchTarget, ProfileTargets } from "../types";

const store = useAppStore();

const info = ref<ProfileTargets | null>(null);

/** 分组标题按界面语言取 profileName（「示例应用」/ Sample App），与微信组区分 */
const profileName = computed(() => {
  const p = info.value;
  if (!p) return "";
  return locale.value === "en" ? p.profileNameEn : p.profileNameZh;
});

/** 拉取 sample 分组数据；失败静默保留上次数据（与主 store 失败不清空语义一致），首次失败则整组不显示 */
async function refresh() {
  try {
    info.value = await api.listLaunchTargets("sample");
  } catch {
    /* dev-only 组件：失败静默保旧值，不置 null（避免轮询期瞬断导致整组消失-重现闪烁） */
  }
}

let timer: ReturnType<typeof setInterval> | null = null;

onMounted(() => {
  void refresh();
  timer = setInterval(() => {
    if (document.visibilityState !== "visible" || store.busy) return;
    void refresh();
  }, 3000);
});

onUnmounted(() => {
  if (timer) {
    clearInterval(timer);
    timer = null;
  }
});

/** 复用 store.runLong（busy 提示/错误 toast/微信组刷新），完成后自刷 sample 列表 */
async function runSampleOp(text: string, fn: () => Promise<void>) {
  await store.runLong(text, fn);
  await refresh();
}

async function launch(x: LaunchTarget) {
  await runSampleOp(t("launching"), () => api.launchInstance("sample", x.path));
}

async function activate(x: LaunchTarget) {
  try {
    await api.activateInstance("sample", x.path, x.pid, x.startedAt);
  } catch (e) {
    store.showMessage(String(e), "error");
  }
  await refresh();
}

function closeInstance(x: LaunchTarget) {
  if (x.pid == null || x.startedAt == null) return;
  void runSampleOp(t("close"), () =>
    api.terminateInstance("sample", x.pid as number, x.startedAt as number),
  );
}

const startTime = (sec: number | null) =>
  sec
    ? new Date(sec * 1000).toLocaleTimeString(locale.value === "en" ? "en-US" : "zh-CN", {
        hour: "2-digit",
        minute: "2-digit",
      })
    : "";
</script>

<template>
  <!-- data-dev-sample 仅为产物验证标记：release 构建产物中 grep 不到该字符串 -->
  <div v-if="info && info.targets.length" data-dev-sample="group">
    <h2 class="section-label">
      {{ profileName }}（{{ info.targets.length }}）
      <span class="tag copy">{{ t("devSampleNote") }}</span>
    </h2>
    <article
      v-for="x in info.targets"
      :key="x.path"
      class="instance"
      :data-state="x.running ? 'running' : 'stopped'"
    >
      <div class="avatar" aria-hidden="true">{{ (x.label || x.appName || "?").slice(0, 1) }}</div>
      <div class="ident">
        <div class="ident-name-line">
          <span class="state-dot" aria-hidden="true"></span>
          <span class="ident-name">{{ x.label || x.appName || x.path }}</span>
        </div>
        <div class="ident-path"><span class="path-text">{{ x.path }}</span></div>
        <div v-if="x.running && x.pid" class="meta-line">
          <span>PID {{ x.pid }}</span>
          <span v-if="x.pid && x.startedAt" class="sep">·</span>
          <span v-if="x.startedAt">{{ t("startedAt", { time: startTime(x.startedAt) }) }}</span>
        </div>
      </div>
      <div class="actions">
        <button v-if="!x.running" class="btn primary sm" :disabled="store.busy" @click="launch(x)">
          <span aria-hidden="true" v-html="icons.play"></span>{{ t("launch") }}
        </button>
        <template v-else>
          <button class="btn sm" :disabled="store.busy" @click="activate(x)">
            <span aria-hidden="true" v-html="icons.target"></span>{{ t("activate") }}
          </button>
          <button class="btn danger sm" :disabled="store.busy" @click="closeInstance(x)">
            <span aria-hidden="true" v-html="icons.power"></span>{{ t("close") }}
          </button>
        </template>
      </div>
    </article>
  </div>
</template>
