// 手机端自己按命令判断风险(docs/mobile.md 第 16 条):删除、push、装依赖、改 CI / 部署 = 高。
// 只写「这条命令是哪一类」,不编造具体后果(桌面没给的字段不显示)。
import { t } from "../i18n";
import type { Text } from "../i18n/home";

// 第二项是 i18n/home.ts 里那句说明的字段名,命中时按当前语言取
type RiskKey = { [K in keyof Text]: Text[K] extends string ? (K extends `risk${string}` ? K : never) : never }[keyof Text];
const RULES: [RegExp, RiskKey][] = [
  [/(^|[\s;&|(`])(sudo\s+)?(rm|rmdir|unlink|shred)(\s|$)/, "riskDelete"],
  [/\bfind\b[^|;&]*\s-delete\b/, "riskDelete"],
  [/\bgit\s+(-C\s+\S+\s+)?push\b/, "riskPush"],
  [/\bgit\s+(-C\s+\S+\s+)?(reset\s+--hard|clean\s+-\S*[fdx]|branch\s+-D|stash\s+(drop|clear)|checkout\s+(--\s|\.)|restore\s+(?!--staged))/, "riskDiscard"],
  [/\b(npm|pnpm|yarn|bun)\s+(install|i|add|update|up|upgrade|remove|rm|uninstall|ci|publish)\b/, "riskDepsPublish"],
  [/\b(pip3?|uv|poetry|pipx|conda)\s+(install|add|sync|uninstall)\b/, "riskDepsUninstall"],
  [/\bcargo\s+(install|add|publish|remove)\b/, "riskDepsPublish"],
  [/\b(brew|apt|apt-get|yum|dnf|apk|gem)\s+(install|upgrade|uninstall|remove)\b/, "riskSoftware"],
  [/\bgo\s+(get|install)\b/, "riskDeps"],
  [/\.github\/workflows|\.gitlab-ci|\.circleci|Jenkinsfile|azure-pipelines|buildkite/i, "riskCi"],
  [/\b(kubectl|terraform|helm|ansible|pulumi)\b|\bdocker\s+push\b|\b(vercel|netlify|wrangler|fly|flyctl|serverless)\s+(deploy|publish)\b|\bdeploy\b/i, "riskDeploy"],
  [/\b(curl|wget)\b[^|]*\|\s*(sudo\s+)?(sh|bash|zsh)\b/, "riskCurlSh"],
  [/(^|[\s;&|(])sudo\s/, "riskSudo"],
  [/\bchmod\s+-R\b|\bchown\s+-R\b|\bmkfs\b|\bdd\s+if=/, "riskPerms"],
];

/** 命中哪一类就返回一句话说明,没命中返回 undefined。 */
export function riskOf(text: string | undefined): string | undefined {
  if (!text) return undefined;
  for (const [re, why] of RULES) if (re.test(text)) return t().home[why];
  return undefined;
}
