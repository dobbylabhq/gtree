// 终端 iframe 页的文字:和手机网页同一份三语表(../../i18n/term.ts),这里没有 nsh。
// 语言先按 navigator.language 起步(拿不到时英文);外层(ui/terminal/Terminal.tsx)发来 {t:"lang", lang} 后切换 ——
// 用户在手机网页的设置里换了语言也跟着变。
import { type Lang, langOf } from "../../i18n/lang";
import { TERM_TEXT, type Text } from "../../i18n/term";

let cur: Lang = langOf(typeof navigator !== "undefined" ? navigator.language : "") ?? "en";
const subs: (() => void)[] = [];

export const termT = (): Text => TERM_TEXT[cur];

/** 换了语言时要重画的地方(动态拼出来的文字)。 */
export function onLangChange(f: () => void) {
  subs.push(f);
}

/** 填 page.html 里的静态文字:`data-i18n="键"` 填文字,`data-i18n-label="键"` 填 aria-label。 */
export function applyStatic() {
  document.documentElement.lang = cur;
  const s = termT() as unknown as Record<string, unknown>;
  for (const el of Array.from(document.querySelectorAll<HTMLElement>("[data-i18n]"))) {
    const v = s[el.dataset.i18n!];
    if (typeof v === "string") el.textContent = v;
  }
  for (const el of Array.from(document.querySelectorAll<HTMLElement>("[data-i18n-label]"))) {
    const v = s[el.dataset.i18nLabel!];
    if (typeof v === "string") el.setAttribute("aria-label", v);
  }
}

export function setTermLang(tag: unknown) {
  const l = langOf(typeof tag === "string" ? tag : "");
  if (!l || l === cur) return;
  cur = l;
  applyStatic();
  for (const f of subs) f();
}
