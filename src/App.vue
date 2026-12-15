<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useAppStore, GITHUB_URL, SITE_URL } from "./stores/appStore";
import { icons } from "./icons";
import { t } from "./i18n";
import { initTheme } from "./prefs";
import { hasConsented, acceptConsent } from "./consent";
import { openUrl } from "./api";
import logo from "./assets/logo.png";
import InstancesView from "./views/InstancesView.vue";
import SettingsView from "./views/SettingsView.vue";

const store = useAppStore();
const active = ref<"instances" | "settings">("instances");

const navItems = computed(() => [
  { key: "instances" as const, label: t("navInstances"), icon: icons.instances },
  { key: "settings" as const, label: t("navSettings"), icon: icons.settings },
]);

const views = {
  instances: InstancesView,
  settings: SettingsView,
};

import { isWindows } from "./platform";
const updateDismissed = ref(false);
const updating = ref(false);

async function updateNow() {
  updating.value = true;
  try {
    await store.updateNow();
  } finally {
    updating.value = false;
  }
}

function openReleasePage() {
  void openUrl(SITE_URL);
}

function openGitHub() {
  void openUrl(GITHUB_URL);
}

const DISCLAIMER_URL = `${GITHUB_URL}/blob/main/DISCLAIMER.md`;

function openDisclaimer() {
  void openUrl(DISCLAIMER_URL);
}

// 浏览器预览没有窗口 API，静默降级
function caption(action: "minimize" | "toggleMaximize" | "close") {
  try {
    const w = getCurrentWindow();
    void (action === "minimize" ? w.minimize() : action === "close" ? w.close() : w.toggleMaximize());
  } catch {
    /* 预览环境 */
  }
}

onMounted(() => {
  document.documentElement.dataset.platform = isWindows ? "windows" : "macos";
  initTheme();
  store.init();
});

const platformFoot = computed(
  () => `v${store.appVersion || "1.0.0"} · ${isWindows ? "Windows" : "macOS"}`,
);
</script>

<template>
  <!-- Windows 自绘 Fluent 标题栏 -->
  <div v-if="isWindows" class="titlebar" data-tauri-drag-region>
    <div class="titlebar-app" data-tauri-drag-region>
      <img class="brand-mark" :src="logo" alt="">
      VXMOpen
    </div>
    <div class="titlebar-spacer" data-tauri-drag-region></div>
    <div class="caption-group">
      <button class="caption-btn" aria-label="minimize" @click="caption('minimize')" v-html="icons.captionMin"></button>
      <button class="caption-btn" aria-label="maximize" @click="caption('toggleMaximize')" v-html="icons.captionMax"></button>
      <button class="caption-btn close" :aria-label="t('close')" @click="caption('close')" v-html="icons.captionClose"></button>
    </div>
  </div>

  <div class="app">
    <!-- 侧边栏（macOS）/ NavigationView（Windows） -->
    <aside class="sidebar">
      <div class="brand">
        <img class="brand-mark" :src="logo" alt="">
        <span class="brand-name">VXMOpen</span>
      </div>
      <nav class="nav" :aria-label="t('navInstances')">
        <button
          v-for="item in navItems"
          :key="item.key"
          class="nav-item"
          :class="{ active: active === item.key }"
          @click="active = item.key"
        >
          <span aria-hidden="true" v-html="item.icon"></span>
          {{ item.label }}
        </button>
      </nav>
      <div class="sidebar-foot">
        <span>{{ platformFoot }}</span>
        <button
          v-if="store.starsText"
          class="star-pill"
          type="button"
          :title="t('starsOnGitHub')"
          :aria-label="t('starsOnGitHub')"
          @click="openGitHub"
        >
          <span aria-hidden="true" v-html="icons.github"></span>
          {{ store.starsText }}
        </button>
        <button
          v-else
          class="gh-btn"
          type="button"
          :title="t('github')"
          :aria-label="t('github')"
          @click="openGitHub"
          v-html="icons.github"
        ></button>
      </div>
    </aside>

    <!-- 主区 -->
    <main class="app-main">
      <div v-if="store.updateAvailable && !updateDismissed" class="update-strip">
        <span aria-hidden="true" v-html="icons.alert"></span>
        <!-- 下载中：横幅内联进度（v1.5），不可关闭；否则展示版本提示与动作按钮 -->
        <template v-if="store.updateProgress !== null">
          <span>{{
            store.updateProgress >= 0
              ? t("updateDownloading", { percent: store.updateProgress })
              : t("updateDownloadingUnknown")
          }}</span>
          <div v-if="store.updateProgress >= 0" class="update-progress">
            <div :style="{ transform: `scaleX(${Math.max(store.updateProgress, 4) / 100})` }"></div>
          </div>
        </template>
        <template v-else>
          <span class="head-fill">{{ t("updateBanner", { version: store.updateVersion }) }}</span>
          <button v-if="store.updateViaUpdater" class="btn sm" :disabled="updating || store.busy" @click="updateNow">
            {{ t("updateInstallNow") }}
          </button>
          <button v-else class="btn sm" @click="openReleasePage">{{ t("updateDownload") }}</button>
        </template>
        <button v-if="store.updateProgress === null" class="dismiss" :aria-label="t('cancel')" @click="updateDismissed = true" v-html="icons.x"></button>
      </div>
      <component :is="views[active]" />
    </main>

    <!-- Toast -->
    <div
      v-if="store.message"
      class="toast"
      :class="store.messageType"
      @click="store.clearMessage()"
    >
      <span aria-hidden="true" v-html="store.messageType === 'error' ? icons.alert : icons.check"></span>
      {{ store.message }}
    </div>

    <!-- Star 提醒（v1.7）：每版本一次轻提示；gh 可用点击直 star（点击即授权），否则跳浏览器。
         位置高于普通 toast，避免与长任务完成提示重叠；超时自动消失（store 侧定时） -->
    <div v-if="store.starPrompt" class="toast star-toast" role="status">
      <span aria-hidden="true" v-html="icons.star"></span>
      <span>{{ t("starPrompt") }}</span>
      <button class="btn sm" @click="store.starNow()">{{ t("starAction") }}</button>
      <button
        class="dismiss"
        :aria-label="t('cancel')"
        @click="store.dismissStarPrompt()"
        v-html="icons.x"
      ></button>
    </div>
  </div>

  <!-- 首次使用风险确认（不可关闭，同意前锁定全部功能） -->
  <div v-if="!hasConsented" class="overlay">
    <div class="dialog consent-dialog" role="dialog" aria-modal="true" :aria-label="t('consentTitle')">
      <div class="dialog-badge" aria-hidden="true" v-html="icons.alert"></div>
      <h3 class="dialog-title">{{ t("consentTitle") }}</h3>
      <ul class="dialog-list">
        <li>{{ t("consentRisk") }}</li>
        <li>{{ t("consentNature") }}</li>
        <li>{{ t("consentUsage") }}</li>
      </ul>
      <!-- 飞书试点风险：并入首次使用确认弹窗，按 profile 分节展示（微信文案与流程不变） -->
      <p class="dialog-group-label">{{ t("consentGroupLark") }}</p>
      <ul class="dialog-list">
        <li>{{ t("consentRiskLark") }}</li>
      </ul>
      <button class="dialog-link" type="button" @click="openDisclaimer">{{ t("consentMore") }}</button>
      <div class="dialog-actions">
        <button class="btn primary" @click="acceptConsent">{{ t("consentAccept") }}</button>
      </div>
    </div>
  </div>
</template>
