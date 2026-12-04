// 界面语言:只有 en / ja / zh 三种。这个文件不引 nsh,终端页(term-web,另一个打包)也用它。
export type Lang = "en" | "ja" | "zh";
export const LANGS: readonly Lang[] = ["en", "ja", "zh"];

/** BCP 47 标签 → 支持的语言;不认识的给 null(由调用方决定退到哪)。 */
export function langOf(tag: string | null | undefined): Lang | null {
  const l = (tag ?? "").toLowerCase();
  if (l.startsWith("zh")) return "zh";
  if (l.startsWith("ja")) return "ja";
  if (l.startsWith("en")) return "en";
  return null;
}

/** 三种写法里按语言挑一种(演示数据、零星的一两句用;成套的文字放 i18n/<区域>.ts)。 */
export type Tri = { en: string; ja: string; zh: string };
