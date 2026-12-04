// 首屏缓存(mobile.md 1c「打开就有内容」):上次从电脑拿到的 agents 存一份在手机本地,下次打开先画出来,连上后原地换成新的。
//
// - 按电脑分开存:键是 `gtree.snap.<电脑标记>`(标记见 E2EChannel.cacheScope,由连接码单向算出;换连接码 = 换标记)。
// - 只存画首屏要的:电脑给的 /api/agents 原样结构里挑字段、长字符串截短,整份封顶(nsh 的 Storage 一共 5MB,终端块缓存也在里面)。
//   存的是电脑给的原始结构而不是界面对象:读回来走同一个 mapAgents,连上后内容没变的卡片沿用同一个对象(不闪)。
// - 过期:超过 MAX_AGE 不用(多天前的「等你」早就不准了,不如显示「正在接上」)。
// - 电脑不再允许这台手机(移除 / 换连接码 / 拒绝)、换了电脑、断开时删掉(boot.ts 的 forgetComputer)。
import { Storage } from "nsh";
import type { ApiAgent, ApiAgents, ApiDelegate, ApiProject, ApiWaiting, ApiWorktree } from "./map";

export const SNAP_PREFIX = "gtree.snap.";
/** 格式版本:字段变了就加一,旧的读到直接丢 */
const VERSION = 1;
/** 多旧就不用了 */
export const MAX_AGE_MS = 7 * 24 * 3600_000;
/** 「等你」卡片比这更旧就不画(那么久了几乎一定已经不等了),只留列表 */
export const ASK_MAX_AGE_MS = 24 * 3600_000;
/** 整份最多这么多字(JSON) */
export const MAX_CHARS = 200_000;
/** 一条线最多带几个 agent、一个项目最多几条线(超出的是「新任务」选线用的空闲线,首屏用不上) */
const MAX_WORKTREES = 300;
const MAX_LINES = 40;

interface Stored {
  v: number;
  /** 存的时刻(ms) */
  at: number;
  data: ApiAgents;
}

const cut = (s: unknown, n: number): string | undefined => (typeof s === "string" ? (s.length > n ? s.slice(0, n) : s) : undefined);

function slimWaiting(w: ApiWaiting | null | undefined): ApiWaiting | null | undefined {
  if (!w) return w;
  return {
    kind: w.kind,
    text: cut(w.text, 600),
    command: cut(w.command, 2000),
    question: cut(w.question, 600),
    detail: Array.isArray(w.detail) ? w.detail.slice(0, MAX_LINES).map((l) => cut(l, 600) ?? "") : undefined,
    truncated: w.truncated,
    options: Array.isArray(w.options) ? w.options.slice(0, 9).map((o) => ({ key: o.key, label: cut(o.label, 300) ?? "", selected: o.selected })) : undefined,
    fp: w.fp,
  };
}

function slimAgent(a: ApiAgent): ApiAgent {
  return {
    id: a.id,
    tab: a.tab,
    agent: a.agent,
    phase: a.phase,
    detail: cut(a.detail, 300),
    updated_at: a.updated_at,
    waiting: slimWaiting(a.waiting),
    stop: a.stop ? { kind: a.stop.kind, resets_at: a.stop.resets_at, at: a.stop.at, urgent: a.stop.urgent } : a.stop,
  };
}

function slimDelegate(d: ApiDelegate): ApiDelegate {
  return { id: d.id, kind: d.kind, from: d.from, to: d.to, program: d.program, body: cut(d.body, 4000), opens_tab: d.opens_tab, verified: d.verified, since: d.since };
}

/** 挑出画首屏要的字段。`keepIdle = false` 时去掉没有 agent 的线(太大时的第二档)。 */
export function slimAgents(data: ApiAgents, keepIdle = true): ApiAgents {
  let budget = MAX_WORKTREES;
  const projects: ApiProject[] = [];
  for (const p of data.projects ?? []) {
    const worktrees: ApiWorktree[] = [];
    for (const w of p.worktrees ?? []) {
      const agents = (w.agents ?? []).map(slimAgent);
      if (!agents.length && (!keepIdle || budget <= 0)) continue;
      budget--;
      worktrees.push({ name: w.name, branch: w.branch, path: w.path, main: w.main, active_at: w.active_at, agents });
    }
    if (worktrees.length) projects.push({ name: p.name, root: p.root, worktrees });
  }
  const out: ApiAgents = { projects, delegates: (data.delegates ?? []).map(slimDelegate) };
  if (Array.isArray(data.starters)) out.starters = data.starters.map((s) => ({ id: s.id, name: s.name }));
  return out;
}

/** 要存的那一串;太大(去掉空闲线也放不下)返回 undefined。 */
export function encodeSnapshot(data: ApiAgents, now: number): string | undefined {
  for (const keepIdle of [true, false]) {
    const s = JSON.stringify({ v: VERSION, at: now, data: slimAgents(data, keepIdle) } satisfies Stored);
    if (s.length <= MAX_CHARS) return s;
  }
  return undefined;
}

/** 读回来:格式不对 / 过期返回 undefined。 */
export function decodeSnapshot(raw: string | null | undefined, now: number): { at: number; data: ApiAgents } | undefined {
  if (!raw) return undefined;
  try {
    const s = JSON.parse(raw) as Stored;
    if (!s || s.v !== VERSION || typeof s.at !== "number" || !s.data || typeof s.data !== "object") return undefined;
    if (now - s.at > MAX_AGE_MS || s.at - now > 60_000) return undefined;
    return { at: s.at, data: s.data };
  } catch {
    return undefined;
  }
}

/** 去掉「在等你」的部分(太旧的缓存用):委派卡片、等你回答的、被迫停下要你处理的;那些 agent 按空闲画。 */
export function dropAsks(data: ApiAgents): ApiAgents {
  return {
    ...data,
    delegates: [],
    projects: (data.projects ?? []).map((p) => ({
      ...p,
      worktrees: (p.worktrees ?? []).map((w) => ({
        ...w,
        agents: (w.agents ?? []).map((a) => {
          const waiting = a.waiting && a.waiting.kind !== "idle" ? undefined : a.waiting;
          const stop = a.stop?.urgent ? undefined : a.stop;
          return { ...a, waiting, stop, phase: a.waiting && !waiting ? "idle" : a.phase };
        }),
      })),
    })),
  };
}

/** 读回来的缓存 → 这次要画的(按存下的时刻决定要不要去掉「等你」)。 */
export function viewOf(snap: { at: number; data: ApiAgents }, now: number): ApiAgents {
  return now - snap.at > ASK_MAX_AGE_MS ? dropAsks(snap.data) : snap.data;
}

const keyOf = (scope: string) => `${SNAP_PREFIX}${scope}`;

/** 读这台电脑的首屏缓存(过期 / 坏了顺手删掉)。 */
export async function loadSnapshot(scope: string, now = Date.now()) {
  try {
    const raw = await Storage.getItem(keyOf(scope));
    const s = decodeSnapshot(raw, now);
    if (raw && !s) await Storage.removeItem(keyOf(scope));
    return s;
  } catch {
    return undefined;
  }
}

/** 电脑推来新的 agents 时调:合并成最多每 SAVE_MS 写一次(干活时电脑推得很勤)。`flush` 立刻写(切后台时)。 */
const SAVE_MS = 1500;
let queued: { scope: string; data: ApiAgents } | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;
export function saveSnapshot(scope: string, data: ApiAgents) {
  queued = { scope, data };
  if (!timer) timer = setTimeout(() => void flushSnapshot(), SAVE_MS);
}
export async function flushSnapshot(now = Date.now()) {
  if (timer) clearTimeout(timer);
  timer = undefined;
  const q = queued;
  queued = undefined;
  if (!q) return;
  const s = encodeSnapshot(q.data, now);
  try {
    if (s) await Storage.setItem(keyOf(q.scope), s);
    // 放不下:别留着一份旧的(会比新的还不准)
    else await Storage.removeItem(keyOf(q.scope));
  } catch {
    /* 配额满了:这次不存 */
  }
}

/** 删掉一台电脑的首屏缓存。 */
export async function clearSnapshot(scope: string) {
  if (queued?.scope === scope) queued = undefined;
  try {
    await Storage.removeItem(keyOf(scope));
  } catch {
    /* 没存过 */
  }
}
/** 只留当前这台电脑的(换了电脑:上一台的不再要)。 */
export async function clearOtherSnapshots(keep: string) {
  if (queued && queued.scope !== keep) queued = undefined;
  try {
    for (const k of await Storage.keys()) if (k.startsWith(SNAP_PREFIX) && k !== keyOf(keep)) await Storage.removeItem(k);
  } catch {
    /* 读不到键就算了 */
  }
}
