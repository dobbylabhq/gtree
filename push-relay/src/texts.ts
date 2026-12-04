// 锁屏上显示的字:由转发服务从这张固定表里取,电脑改不了(电脑私钥被偷,也只能推这一句)。
// 语言跟手机注册时报的走(票里记着)。真正的内容(哪条线、在等什么)在加密的 `g.e` 里,点开后 App 自己解。

export const LANGS = ["zh", "en", "ja"] as const;
export type Lang = (typeof LANGS)[number];

export const ALERT: Record<Lang, { title: string; body: string }> = {
  zh: { title: "gtree", body: "有 agent 在等你,点开看看" },
  en: { title: "gtree", body: "An agent is waiting for you" },
  ja: { title: "gtree", body: "エージェントがあなたを待っています" },
};

export function isLang(v: unknown): v is Lang {
  return typeof v === "string" && (LANGS as readonly string[]).includes(v);
}
