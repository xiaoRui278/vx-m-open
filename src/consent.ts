/** 首次使用风险确认：同意前锁定整个应用界面，持久化到 localStorage */
import { ref } from "vue";

const CONSENT_KEY = "vxm.consent";

export const hasConsented = ref(localStorage.getItem(CONSENT_KEY) === "1");

export function acceptConsent() {
  hasConsented.value = true;
  localStorage.setItem(CONSENT_KEY, "1");
}
