import type { Doc } from "./types";
import { t, getLang } from "./i18n";

const locale = () => (getLang() === "zh" ? "zh-CN" : "en-US");

export function fmtSize(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / 1024 / 1024).toFixed(1)} MB`;
  return `${(n / 1024 / 1024 / 1024).toFixed(2)} GB`;
}

export function fmtDate(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString(locale());
}

/** Metadata dates come straight from the file (ISO or PDF `D:2024…` strings): show them as found. */
export function fmtMetaDate(s: string | null): string {
  if (!s) return "—";
  const d = new Date(s);
  return Number.isNaN(d.getTime()) ? s : d.toLocaleString(locale());
}

const STATUS_TEXT: Record<string, () => string> = {
  pending: () => t("索引中"),
  too_large: () => t("文件过大，仅文件名"),
  partial: () => t("大文件，仅索引前几页"),
  needs_ocr: () => t("需要 OCR"),
  ocr_unavailable: () => t("未安装 OCR"),
  unsupported: () => t("仅元数据"),
  protected: () => t("需要密码"),
  error: () => t("提取失败"),
};

/** Resolved lazily so the text follows the current interface language. */
export const STATUS_LABEL: Record<string, string> = new Proxy({} as Record<string, string>, {
  get: (_, key) => (typeof key === "string" && Object.prototype.hasOwnProperty.call(STATUS_TEXT, key) ? STATUS_TEXT[key]() : undefined),
  has: (_, key) => typeof key === "string" && Object.prototype.hasOwnProperty.call(STATUS_TEXT, key),
});

export function displayName(d: Doc): string {
  return d.title && d.title.trim() ? d.title : d.name;
}
