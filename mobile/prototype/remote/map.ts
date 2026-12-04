// 把桌面 /api/agents 的结构映射成界面用的 Agent。桌面没给的字段(它最后说的话、后果描述…)一律留空,不编造。
import type { Agent, Ask, Status } from "../data";
import { riskOf } from "./risk";
import { t } from "../i18n";

export interface ApiOption {
  key: string;
  label: string;
  selected?: boolean;
}
/** 电脑从终端画面认出来的那块提示的指纹;按选项时原样带回去,电脑对得上才按。 */
export interface ApiFp {
  question: string;
  detail: string;
  options: string;
}
export interface ApiWaiting {
  kind?: string;
  text?: string;
  command?: string;
  /** 终端里的问句原文(「Do you want to proceed?」) */
  question?: string;
  /** 问句上面那段:第一行是工具名(「Bash command」「Create file」),往下是说明 / 命令 / 要写的内容 */
  detail?: string[];
  /** 命令太长,开头滚出了电脑的屏幕:detail 只是后半截 */
  truncated?: boolean;
  /** 终端里的真实选项(编号就是要按的键)。电脑认不出画面时没有 —— 手机不猜,让人去终端里答 */
  options?: ApiOption[];
  fp?: ApiFp;
}
export interface ApiAgent {
  id?: string;
  tab?: string | number;
  agent?: string;
  phase?: string;
  detail?: string;
  prompt?: string;
  updated_at?: number;
  waiting?: ApiWaiting | null;
  /** 被迫停下(额度用完、断网……)。电脑 `remote.rs` 的 `stop_json` */
  stop?: ApiStop | null;
}
export interface ApiStop {
  kind?: string;
  resets_at?: number | null;
  at?: number;
  /** 要你处理(红);false = 断网 / 额度还没到点(琥珀,不进「等你」) */
  urgent?: boolean;
}
export interface ApiWorktree {
  name?: string;
  branch?: string;
  path?: string;
  /** 项目本身那个目录(不是另外切出来的 worktree) */
  main?: boolean;
  /** 这条线上 agent 最后一次有动静(unix 秒);没有过是 null */
  active_at?: number | null;
  agents?: ApiAgent[];
}
export interface ApiProject {
  name?: string;
  root?: string;
  worktrees?: ApiWorktree[];
}
/** 待批准的委派卡片(电脑 `remote.rs` 的 `with_delegates`)。 */
export interface ApiDelegate {
  id?: string;
  kind?: string;
  from?: string;
  to?: string;
  program?: string;
  /** 电脑界面语言的一句话(手机按上面几项自己拼,这句只作兜底) */
  line?: string;
  body?: string;
  opens_tab?: boolean;
  verified?: boolean;
  since?: number;
}
/** 电脑上装了、能从手机新开任务的 agent(老电脑没有这个字段 = 不支持新开任务)。 */
export interface ApiStarter {
  id?: string;
  name?: string;
}
export interface ApiAgents {
  projects?: ApiProject[];
  delegates?: ApiDelegate[];
  starters?: ApiStarter[];
}

/** 能新开任务的一条线(「新任务」面板选「在哪做」用)。 */
export interface Line {
  /** 电脑上的完整路径(开任务时原样带回去) */
  path: string;
  project: string;
  name: string;
  branch: string;
  main: boolean;
  /** 最近有动静(unix 秒),0 = 没有过 */
  activeAt: number;
  /** 这条线上现在最「急」的状态:有在等你的就是 waiting,否则有在干活的就是 working */
  status: Status;
}
export interface Starter {
  id: string;
  name: string;
}

/** 电脑给的项目 → 能新开任务的线(电脑已经去掉了 AI 临时目录;没有路径的不要)。 */
export function mapLines(data: ApiAgents): Line[] {
  const out: Line[] = [];
  for (const p of data.projects ?? []) {
    for (const w of p.worktrees ?? []) {
      if (typeof w.path !== "string" || !w.path) continue;
      const st = (w.agents ?? []).map((a) => (a.phase === "error" && a.stop?.urgent ? "waiting" : statusOf(a)));
      const status: Status = st.includes("waiting") ? "waiting" : st.includes("working") ? "working" : "idle";
      out.push({
        path: w.path,
        project: p.name ?? "",
        name: w.name ?? "",
        branch: w.branch ?? "",
        main: w.main === true,
        activeAt: typeof w.active_at === "number" ? w.active_at : 0,
        status,
      });
    }
  }
  return out;
}

/** 老电脑(没有 starters)返回 null:手机上不显示新开任务的入口。 */
export function mapStarters(data: ApiAgents): Starter[] | null {
  if (!Array.isArray(data.starters)) return null;
  return data.starters.filter((s) => s && typeof s.id === "string" && s.id).map((s) => ({ id: s.id!, name: s.name || s.id! }));
}

/** 委派卡片在手机上的 id 前缀(推送里的 card 也是这样:`d:<电脑上的卡片 id>`)。 */
export const DELEGATE_PREFIX = "d:";
export const isDelegateId = (id: string) => id.startsWith(DELEGATE_PREFIX);

const DELEGATE_KINDS = ["open", "send", "interrupt", "approve"] as const;

function delegateTitle(d: { kind: string; to: string; program: string }): string {
  switch (d.kind) {
    case "open":
      return t().home.dOpen(d.to, d.program || "agent");
    case "send":
      return t().home.dSend(d.to, d.program || "agent");
    case "interrupt":
      return t().home.dInterrupt(d.to, d.program || "agent");
    default:
      return t().home.dApprove;
  }
}

/** 电脑给的委派卡片 → 「等你」页的卡(一张卡一个条目,不进「全部」)。「这个项目总是允许」手机上不给,只在电脑上点。 */
export function mapDelegates(data: ApiAgents): Agent[] {
  const out: Agent[] = [];
  for (const d of data.delegates ?? []) {
    if (!d || typeof d.id !== "string" || !d.id) continue;
    const kind = (DELEGATE_KINDS as readonly string[]).includes(d.kind ?? "") ? (d.kind as (typeof DELEGATE_KINDS)[number]) : "approve";
    const to = d.to ?? "";
    const [project, worktree] = to.includes(" / ") ? to.split(" / ", 2) : ["", to];
    const info = { kind, from: d.from ?? "", to, program: d.program ?? "", verified: d.verified === true };
    const ask: Ask = {
      kind: "delegate",
      delegate: info,
      title: delegateTitle(info),
      detail: d.body ?? "",
      // 认不出是谁发的:标琥珀、按住才批准
      risk: info.verified ? "low" : "high",
      consequence: info.verified ? undefined : t().home.dUnverified,
      options: [
        { id: "allow", key: "approve", label: d.opens_tab ? t().home.approveStart : kind === "interrupt" ? t().home.approveStop : t().home.approve, tone: "primary" },
        { id: "deny", key: "deny", label: t().home.deny, hint: t().home.denyHintDelegate, tone: "secondary" },
      ],
      minutes: 0,
      since: typeof d.since === "number" ? d.since : undefined,
    };
    ask.sig = JSON.stringify([d.id, kind, info.to, ask.detail]);
    const id = `${DELEGATE_PREFIX}${d.id}`;
    const agent: Agent = { id, project, worktree, branch: "", status: "waiting", doing: "", ask, changes: [] };
    const sig = JSON.stringify(agent);
    const old = dcache.get(id);
    if (old && old.sig === sig) out.push(old.agent);
    else {
      dcache.set(id, { sig, agent });
      out.push(agent);
    }
  }
  const seen = new Set(out.map((a) => a.id));
  for (const k of [...dcache.keys()]) if (!seen.has(k)) dcache.delete(k);
  return out;
}
const dcache = new Map<string, { sig: string; agent: Agent }>();

const WORKING = /^(working|running|busy|thinking|active|streaming|tool|generating)/i;

function statusOf(a: ApiAgent): Status {
  if (a.waiting && a.waiting.kind !== "idle") return "waiting";
  if (a.phase && WORKING.test(a.phase)) return "working";
  return "idle";
}

/** 「以后这类都允许」那一项:Claude Code 的原文里带 always allow / don't ask again。 */
const ALWAYS = /always allow|don't ask again|do not ask again/i;

/** 终端里的真实选项 → 界面的选项。permission:第 1 项是允许,以 No 开头的是拒绝,「always allow」那项是「以后这类都允许」
 *  (原文放进 hint,写清放行范围);别的(切到自动模式之类)手机上不给,要在终端里选。question:原样。
 *  电脑没认出画面(没有选项)就一个都不给 —— 不再猜「1 / 2 / esc」。 */
function optionsOf(kind: "permission" | "question", raw: ApiOption[] | undefined): Ask["options"] {
  const opts = (raw ?? []).filter((o) => o && o.key != null && o.label != null);
  if (kind === "question") {
    return opts.map((o) => ({ id: `k${o.key}`, key: String(o.key), label: o.label, tone: "secondary" as const }));
  }
  const out: Ask["options"] = [];
  opts.forEach((o, i) => {
    const key = String(o.key);
    if (i === 0) out.push({ id: "allow", key, label: t().home.allow, tone: "primary" });
    else if (/^no\b/i.test(o.label.trim())) out.push({ id: "deny", key, label: t().home.deny, hint: t().home.denyHint, tone: "secondary" });
    else if (ALWAYS.test(o.label) && !out.some((x) => x.id === "always"))
      out.push({ id: "always", key, label: t().home.alwaysAllow, hint: o.label, tone: "secondary" });
  });
  // 没有「No」那一项(老版本 / 别的提示):拒绝按 esc
  if (out.length > 0 && !out.some((o) => o.id === "deny")) out.push({ id: "deny", key: "esc", label: t().home.deny, hint: t().home.denyHint, tone: "secondary" });
  return out;
}

function titleOf(w: ApiWaiting): string {
  const head = w.truncated ? "" : (w.detail?.[0] ?? "");
  if (/bash|command/i.test(head) || w.command) return t().home.askRun;
  if (/edit|write|create|file|修改|文件/i.test(head || (w.text ?? ""))) return t().home.askEdit;
  return t().home.askNod;
}

/** 卡片上等宽显示的正文:终端里的说明 + 命令(去掉第一行的工具名);认不出画面时退回 hook 给的一句话。 */
function bodyOf(w: ApiWaiting, kind: "permission" | "question"): string {
  const d = w.detail ?? [];
  if (kind === "question") return [...d, w.question].filter(Boolean).join("\n") || w.text || "";
  // 截断时第一行已经不是工具名了,整段都是命令的后半截
  if (w.truncated && d.length > 0) return d.join("\n");
  if (d.length > 1) return d.slice(1).join("\n");
  return w.command ?? w.text ?? "";
}

function askOf(w: ApiWaiting, since: number | undefined): Ask {
  const kind: "permission" | "question" = w.kind === "question" ? "question" : "permission";
  const detail = bodyOf(w, kind);
  const why = kind === "permission" ? riskOf(detail) : undefined;
  // 有指纹才给按钮:按的时候电脑要拿它核对画面
  const options = w.fp ? optionsOf(kind, w.options) : [];
  const ask: Ask = {
    kind,
    title: kind === "question" ? t().home.askQuestion : titleOf(w),
    detail,
    truncated: !!w.truncated,
    risk: kind === "permission" ? (why ? "high" : "low") : undefined,
    consequence: why,
    options: why ? options.filter((o) => o.id !== "always") : options,
    minutes: 0,
    since,
    fp: w.fp,
  };
  ask.sig = JSON.stringify([kind, detail, options.map((o) => [o.key, o.label]), w.fp?.question, w.fp?.detail, w.fp?.options]);
  return ask;
}

/** 「额度用完 · 5:00 恢复」(手机自己的语言和 12 / 24 小时制)。 */
export function stopText(s: ApiStop, nowSec: number): string {
  const kind = s.kind ?? "";
  const sub = t().home.stopSub(kind);
  if (kind !== "usage_limit" || !s.resets_at || s.resets_at <= nowSec) return sub;
  const at = new Date(s.resets_at * 1000);
  const clock = at.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  const day = (d: Date) => Math.floor((d.getTime() - d.getTimezoneOffset() * 60000) / 86400000);
  const diff = day(at) - day(new Date(nowSec * 1000));
  const back = diff <= 0 ? t().home.stopBackAt(clock) : diff === 1 ? t().home.stopBackTomorrow(clock) : t().home.stopBackOn(at.getMonth() + 1, at.getDate(), clock);
  return `${sub} · ${back}`;
}

/** 被迫停下、要你处理的:当成一张「去终端里处理」的卡(没有选项,按钮是「在终端里回答」)。 */
function stopAsk(s: ApiStop): Ask {
  const nowSec = Math.floor(Date.now() / 1000);
  const ask: Ask = { kind: "question", title: stopText(s, nowSec), detail: t().home.stopHow(s.kind ?? ""), options: [], minutes: 0, since: s.at };
  ask.sig = JSON.stringify(["stop", s.kind, s.at, s.resets_at]);
  return ask;
}

/** 同一个 agent 内容没变就沿用上一次的对象(Each / If 不重建、卡片不闪)。 */
const cache = new Map<string, { sig: string; agent: Agent }>();

export function mapAgents(data: ApiAgents): Agent[] {
  const out: Agent[] = [];
  const seen = new Set<string>();
  for (const p of data.projects ?? []) {
    for (const w of p.worktrees ?? []) {
      for (const a of w.agents ?? []) {
        const id = String(a.id || a.tab || `${p.name}/${w.name}`);
        seen.add(id);
        const stop = a.phase === "error" ? a.stop : undefined;
        const status: Status = stop?.urgent ? "waiting" : statusOf(a);
        const ask = stop?.urgent ? stopAsk(stop) : status === "waiting" && a.waiting ? askOf(a.waiting, a.updated_at) : undefined;
        const agent: Agent = {
          id,
          project: p.name ?? "",
          worktree: w.name ?? "",
          branch: w.branch ?? "",
          status,
          doing: stop ? stopText(stop, Math.floor(Date.now() / 1000)) : a.waiting?.kind === "idle" ? (a.waiting.text ?? "") : (a.detail ?? ""),
          ask,
          changes: [],
          tab: a.tab != null && a.tab !== "" ? String(a.tab) : undefined,
          program: typeof a.agent === "string" && a.agent ? a.agent : undefined,
        };
        const sig = JSON.stringify(agent);
        const old = cache.get(id);
        if (old && old.sig === sig) out.push(old.agent);
        else {
          cache.set(id, { sig, agent });
          out.push(agent);
        }
      }
    }
  }
  for (const k of [...cache.keys()]) if (!seen.has(k)) cache.delete(k);
  return out;
}

/** 等了几分钟(按当前时间现算)。 */
export function askMinutes(ask: Ask, nowSec: number): number {
  return ask.since ? Math.max(0, Math.floor((nowSec - ask.since) / 60)) : ask.minutes;
}
