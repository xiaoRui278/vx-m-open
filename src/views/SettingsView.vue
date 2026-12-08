<script setup lang="ts">
import { computed, ref } from "vue";
import { useAppStore, SITE_URL } from "../stores/appStore";
import { locale, setLocale, t, type Locale } from "../i18n";
import { setTheme, theme, type Theme } from "../prefs";
import { openUrl } from "../api";
import { isWindows as sharedIsWindows } from "../platform";
import wechatQrImg from "../assets/donate-wechat.png";
import alipayQrImg from "../assets/donate-alipay.png";

const store = useAppStore();
const isWindows = sharedIsWindows;

const langOptions = computed(() => [
  { value: "zh" as Locale, label: "中文" },
  { value: "en" as Locale, label: "English" },
]);

const themeOptions = computed(() => [
  { value: "system" as Theme, label: t("themeSystem") },
  { value: "light" as Theme, label: t("themeLight") },
  { value: "dark" as Theme, label: t("themeDark") },
]);

// ---- 检查更新 ----
const checking = ref(false);
const checkResult = ref<"" | "ok" | "new" | "fail">("");

async function checkUpdate() {
  checking.value = true;
  checkResult.value = "";
  const result = await store.checkUpdate();
  checkResult.value = result;
  checking.value = false;
}

// 一键更新（updater 可用时提供；失败后 store.updateViaUpdater 置 false，自动降级为仅「前往下载」）
const updating = ref(false);

async function updateNow() {
  updating.value = true;
  try {
    await store.updateNow();
  } finally {
    updating.value = false;
  }
}

/** 缓存来源时间展示（v1.5）：manifestFetchedAt 为 Unix 秒 */
const remoteCacheDate = computed(() =>
  store.manifestFetchedAt
    ? new Date(store.manifestFetchedAt * 1000).toLocaleString(localeTimeTag())
    : "—",
);

function localeTimeTag() {
  return localStorage.getItem("vxm.locale") === "en" ? "en-US" : "zh-CN";
}

function openSite() {
  void openUrl(SITE_URL);
}

function openAfdian() {
  void openUrl("https://afdian.com/a/vxm-open");
}

const versionText = computed(() => {
  const suffix = isWindows ? t("versionSuffixWin") : t("versionSuffixMac");
  return `v${store.appVersion || "1.0.0"}${suffix}`;
});
</script>

<template>
  <!-- 页头 -->
  <header class="page-head">
    <div class="head-fill">
      <h1 class="page-title">{{ t("settingsTitle") }}</h1>
      <p class="page-sub">{{ t("settingsSub") }}</p>
    </div>
  </header>

  <div class="content">
    <!-- 通用 -->
    <div class="settings-group">
      <div class="setting-row">
        <span class="setting-key">{{ t("language") }}</span>
        <span class="setting-val">
          <select class="setting-select" :value="locale" @change="setLocale(($event.target as HTMLSelectElement).value as Locale)">
            <option v-for="opt in langOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
          </select>
        </span>
      </div>
      <div class="setting-row">
        <span class="setting-key">{{ t("theme") }}</span>
        <span class="setting-val">
          <select class="setting-select" :value="theme" @change="setTheme(($event.target as HTMLSelectElement).value as Theme)">
            <option v-for="opt in themeOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
          </select>
        </span>
      </div>
    </div>

    <!-- 环境 -->
    <div class="settings-group">
      <div class="setting-row">
        <span class="setting-key">{{ t("wechatPath") }}</span>
        <span class="setting-val"><span class="path-text">{{ store.info?.path ?? "—" }}</span></span>
      </div>
      <div v-if="!isWindows" class="setting-row">
        <span class="setting-key">{{ t("copyLocation") }}</span>
        <span class="setting-val">{{ t("copyLocationVal") }}</span>
      </div>
      <div v-else class="setting-row">
        <span class="setting-key">{{ t("detectMethod") }}</span>
        <span class="setting-val">{{ t("detectMethodVal") }}</span>
      </div>
      <div v-if="isWindows" class="setting-row">
        <span class="setting-key">{{ t("dataLocation") }}</span>
        <span class="setting-val">{{ t("dataLocationVal") }}</span>
      </div>
    </div>

    <!-- 关于 -->
    <div class="settings-group">
      <div class="setting-row">
        <span class="setting-key">{{ t("version") }}</span>
        <span class="setting-val">
          {{ versionText }}
          <template v-if="checking"><span class="spinner" style="display: inline-block; vertical-align: -2px; margin-left: 8px"></span> {{ t("checking") }}</template>
          <template v-else-if="store.updateAvailable">
            <span style="margin-left: 8px">{{ t("updateAvailable", { version: store.updateVersion }) }}</span>
            <button v-if="store.updateViaUpdater" class="btn sm" style="margin-left: 8px" :disabled="updating || store.busy" @click="updateNow">
              <span v-if="updating" class="spinner" style="display: inline-block; vertical-align: -2px"></span>
              {{ t("updateInstallNow") }}
            </button>
            <!-- 「前往下载」仅在一键更新不可用/已失败时作为兜底，与顶部横幅一致 -->
            <button v-else class="btn sm" style="margin-left: 8px" @click="openSite">{{ t("updateDownload") }}</button>
          </template>
          <template v-else-if="checkResult === 'ok'"><span style="margin-left: 8px">{{ t("upToDate") }}</span></template>
          <template v-else-if="checkResult === 'fail'"><span style="margin-left: 8px">{{ t("checkFailed") }}</span></template>
          <button class="btn sm" style="margin-left: 8px" :disabled="checking" @click="checkUpdate">
            {{ t("checkUpdate") }}
          </button>
        </span>
      </div>
      <div class="setting-row">
        <span class="setting-key">{{ t("website") }}</span>
        <span class="setting-val">
          <button class="link-btn" @click="openSite">{{ SITE_URL }}</button>
        </span>
      </div>
      <div class="setting-row">
        <span class="setting-key">{{ t("remoteStatusKey") }}</span>
        <span class="setting-val">
          <template v-if="store.manifestSource === 'fresh'">{{ t("remoteSourceFresh") }}</template>
          <template v-else-if="store.manifestSource === 'cache'">{{ t("remoteSourceCache", { date: remoteCacheDate }) }}</template>
          <template v-else>{{ t("remoteSourceDefault") }}</template>
          <span v-if="store.manifestStale" class="remote-stale">{{ t("remoteStale") }}</span>
        </span>
      </div>
      <div class="setting-row">
        <span class="setting-key">{{ t("disclaimer") }}</span>
        <span class="setting-val">{{ isWindows ? t("statementWinVal") : t("statementVal") }}</span>
      </div>
    </div>

    <!-- 支持作者 -->
    <div class="settings-group donate-group">
      <div class="donate-lead">
        <span class="donate-title">{{ t("donateTitle") }}</span>
        <span class="donate-sub">{{ t("donateSub") }}</span>
      </div>
      <div class="donate-qrs">
        <figure class="donate-item">
          <img class="donate-qr" :src="wechatQrImg" :alt="t('donateWechat')" draggable="false" />
          <figcaption>{{ t("donateWechat") }}</figcaption>
        </figure>
        <figure class="donate-item">
          <img class="donate-qr" :src="alipayQrImg" :alt="t('donateAlipay')" draggable="false" />
          <figcaption>{{ t("donateAlipay") }}</figcaption>
        </figure>
      </div>
      <div class="donate-afdian">
        <button class="link-btn" @click="openAfdian">{{ t("donateAfdian") }}</button>
      </div>
    </div>
  </div>
</template>
