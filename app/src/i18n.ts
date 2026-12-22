import { useSyncExternalStore } from "react";
import { en as enA } from "./i18n/en.a";
import { en as enB } from "./i18n/en.b";
import { en as enC } from "./i18n/en.c";

/**
 * Interface language. The Chinese text itself is the key: `t("扫描")` is returned as written for Chinese and looked up
 * in the English dictionaries otherwise (a missing entry falls back to the Chinese, never to nothing).
 * `{name}` placeholders are filled from `vars`: `t("第 {n} 页", { n: 3 })`.
 */
export type Lang = "zh" | "en";
export const LANGS: { code: Lang; label: string }[] = [
  { code: "zh", label: "中文" },
  { code: "en", label: "English" },
];

const EN: Record<string, string> = { ...enA, ...enB, ...enC };
const KEY = "xms.lang";

function initial(): Lang {
  try {
    const saved = localStorage.getItem(KEY);
    if (saved === "zh" || saved === "en") return saved;
  } catch {
    /* storage unavailable */
  }
  return typeof navigator !== "undefined" && navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en";
}

let current: Lang = initial();
const listeners = new Set<() => void>();
if (typeof document !== "undefined") document.documentElement.lang = current === "zh" ? "zh-CN" : "en";

export function getLang(): Lang {
  return current;
}

export function setLang(lang: Lang) {
  if (lang === current) return;
  current = lang;
  try {
    localStorage.setItem(KEY, lang);
  } catch {
    /* storage unavailable */
  }
  if (typeof document !== "undefined") document.documentElement.lang = lang === "zh" ? "zh-CN" : "en";
  listeners.forEach((l) => l());
}

/** Re-renders the calling component when the language changes. Call it in the app root (children re-render with it). */
export function useLang(): Lang {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => current,
  );
}

export function t(zh: string, vars?: Record<string, string | number>): string {
  const s = current === "en" ? (EN[zh] ?? zh) : zh;
  return vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : s;
}
