import { useState } from "react";
import { api } from "../api";
import { t } from "../i18n";

/** Asks for the password of a protected PDF. The password is not stored; only a plain copy is kept in memory for this run. */
export function UnlockForm({ id, onUnlocked }: { id: number; onUnlocked: () => void }) {
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const message = (e: unknown) => {
    const s = String(e);
    if (s.includes("wrong-password")) return t("密码不正确");
    if (s.includes("owner-password-needed")) return t("此文件限制了修改，请输入权限（拥有者）密码");
    if (s.includes("not-protected")) return t("此文件没有加密");
    return s;
  };
  return (
    <form
      className="unlock-form"
      onSubmit={async (e) => {
        e.preventDefault();
        if (busy || !pw) return;
        setBusy(true);
        setErr(null);
        try {
          await api.unlockPdf(id, pw);
          setPw("");
          onUnlocked();
        } catch (x) {
          setErr(message(x));
        } finally {
          setBusy(false);
        }
      }}
    >
      <div className="unlock-icon" aria-hidden>🔒</div>
      <div className="unlock-title">{t("此 PDF 需要密码")}</div>
      <p className="muted">{t("输入密码后才能预览和搜索正文。密码不会被保存。")}</p>
      <input type="password" value={pw} autoFocus placeholder={t("密码")} autoComplete="off" onChange={(e) => setPw(e.target.value)} />
      {err && <p className="pe-error">{err}</p>}
      <button type="submit" className="primary" disabled={busy || !pw}>{busy ? t("解锁中…") : t("解锁")}</button>
    </form>
  );
}
