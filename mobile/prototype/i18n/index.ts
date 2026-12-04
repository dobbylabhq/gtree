// 手机网页的界面文字(三语)。用法:`t().chat.send`、`t().home.waited(3)`。
//
// 为什么不用 nsh 自带的 `nsh/i18n`(locales/*.yml + `t("key")`):键是字符串,漏翻一种只会悄悄回退到英文;
// 终端页(term-web,独立打包的 iframe)也用不上。这里照电脑端 Rust 的做法:每个区域一个接口 + 三个 const,
// 漏一种语言、漏一个字段都是类型错误。
//
// 语言:设置里选的(存在 Storage)> 手机系统语言(en / ja / zh 之一)> 电脑 hello 给的 lang > 英文。
// `t()` 读的是 signal,放在 JSX 里会跟着切换;已经算好存进状态的字符串(toast、连接原因)下次重算才换。
import { locale, signal, Storage } from "nsh";
import { type Lang, langOf, type Tri } from "./lang";
import * as chat from "./chat";
import * as common from "./common";
import * as guide from "./guide";
import * as home from "./home";
import * as misc from "./misc";
import * as remote from "./remote";
import * as settings from "./settings";
import * as task from "./task";
import * as term from "./term";

export type { Lang, Tri } from "./lang";

const pack = (l: Lang) => ({
  common: common[l],
  home: home[l],
  chat: chat[l],
  settings: settings[l],
  guide: guide[l],
  remote: remote[l],
  term: term[l],
  misc: misc[l],
  task: task[l],
});
export type Strings = ReturnType<typeof pack>;
const ALL: Record<Lang, Strings> = { en: pack("en"), ja: pack("ja"), zh: pack("zh") };

/** 用户在设置里选的:"auto" = 跟手机。 */
export type LangPref = "auto" | Lang;
const PREF_KEY = "gtree.lang";
const prefSig = signal<LangPref>("auto");
const desktopSig = signal<Lang | null>(null);

function systemLang(): Lang | null {
  try {
    return langOf(locale());
  } catch {
    return null;
  }
}

/** 现在用的语言。 */
export function lang(): Lang {
  const p = prefSig();
  if (p !== "auto") return p;
  return systemLang() ?? desktopSig() ?? "en";
}
/** 当前语言的全部文字。 */
export const t = (): Strings => ALL[lang()];
/** 按当前语言挑一种写法(演示数据等零星文字)。 */
export const tr = (o: Tri): string => o[lang()];

export const langPref = () => prefSig();
/** `persist = false`:只这一次(演示地址里的 `&lang=ja`,走查截图用),不存。 */
export function setLangPref(p: LangPref, persist = true) {
  prefSig.set(p);
  if (persist) void Storage.setItem(PREF_KEY, p).catch(() => {});
}
/** 电脑 hello 里的 lang(手机系统语言不是三种之一时才用)。 */
export const setDesktopLang = (tag: string | undefined) => desktopSig.set(langOf(tag));

/** 启动时读一次存下的选择。 */
export async function loadLangPref() {
  try {
    const v = await Storage.getItem(PREF_KEY);
    // 注意 v 可能是 null:别写成 `langOf(v) === v`(null === null 会把偏好设成 null,整个界面拿不到文字)
    if (v === "auto" || (v !== null && langOf(v) === v)) prefSig.set(v as LangPref);
  } catch {
    // 读不到就跟手机
  }
}
