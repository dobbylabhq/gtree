// 原型的状态:信号都是私有的,页面经这些函数读写。
import { batch, signal } from "nsh";
import { AGENTS, type Agent, CONFLICTS, DEMO_DELEGATES, PROJECTS } from "./data";
import { isRemote, setCachedAt } from "./source";
import type { Line, Starter } from "./remote/map";
import { t } from "./i18n";

// 数据来源由 boot 决定:演示时 enterDemo() 灌进假数据,真连时 applyRemote() 灌桌面给的。
const agents = signal<Agent[]>([]);
/** 待批准的委派卡片(id 是 `d:<电脑上的卡片 id>`):进「等你」队列,不进「全部」。 */
const delegates = signal<Agent[]>([]);
/** 「等你」卡片的顺序(滑走 = 先放一放,挪到队尾)。 */
const queue = signal<string[]>([]);
/** 今天在手机上处理掉的个数。 */
const handled = signal(0);
/** 已经留过话的「在改同一个文件」(id → 让谁等)。 */
const notes = signal<Record<string, string>>({});

/** 刚从手机新开的任务:电脑还没报来它的会话之前先占个位(id `new:<标签>`),报来同一个标签的会话后就让给它。 */
const started = signal<(Agent & { at: number })[]>([]);
const STARTED_PREFIX = "new:";
/** 占位最多留多久(电脑一直没报来会话:没装 hook、agent 起不来) */
const STARTED_TTL_MS = 10 * 60_000;
const unmatched = () => started().filter((p) => !agents().some((a) => a.tab === p.tab));

export const allAgents = () => [...unmatched(), ...agents()];
/** 「全部」里的项目分组:演示用固定顺序,真连按桌面给的顺序。 */
export const projectNames = () => (isRemote() ? [...new Set(allAgents().map((a) => a.project))] : PROJECTS);
/** 按 id 找;`new:<标签>`(刚新开的)在电脑报来会话后就是那个会话。 */
export const agentById = (id: string) =>
  agents().find((a) => a.id === id) ??
  delegates().find((a) => a.id === id) ??
  (id.startsWith(STARTED_PREFIX) ? (agents().find((a) => a.tab === id.slice(STARTED_PREFIX.length)) ?? started().find((a) => a.id === id)) : undefined);
export const conflictById = (id: string) => CONFLICTS.find((c) => c.id === id);
export const waitingQueue = () => queue().map((id) => agentById(id)!).filter(Boolean);
export const handledCount = () => handled();
export const noteFor = (conflictId: string) => notes()[conflictId];

/** 在终端里直接按了数字:立刻算回答(终端已经收到了,没法撤回)。 */
export const answerNow = (id: string, label: string) => answer(id, label);

/** 刚回答、还没真正发出去的那一个(约 2 秒,可撤回)。 */
export interface PendingAnswer {
  id: string;
  label: string;
  /** 真连时:要按的键。 */
  key?: string;
  /** 真连时:回答的那块提示的指纹(点的那一刻记下,发出去时原样带上)。 */
  fp?: { question: string; detail: string; options: string };
  /** 撤回条上的字:「已允许」「已拒绝」「已选 2」。 */
  verb: string;
}
const pending = signal<PendingAnswer | null>(null);
let pendingTimer: ReturnType<typeof setTimeout> | undefined;
export const pendingAnswer = () => pending();
export const UNDO_MS = 2000;

/** 撤回期过后真正发出去的那一个:sending = 等电脑回话(超过 SENDING_SHOW_MS 才显示「正在送…」),done = 电脑按下了(「已送到」,
 *  DELIVERED_MS 后收起)。失败不在这里:清掉、弹提示、卡片放回来。连着答下一张时直接让位给新的撤回条。 */
export interface Delivery {
  n: number;
  id: string;
  who: string;
  state: "sending" | "done";
}
const delivery = signal<Delivery | null>(null);
let deliverySeq = 0;
let deliveryTimer: ReturnType<typeof setTimeout> | undefined;
export const deliveryState = () => delivery();
export const SENDING_SHOW_MS = 300;
export const DELIVERED_MS = 1600;
function deliveryStart(id: string): number {
  if (deliveryTimer) clearTimeout(deliveryTimer);
  deliveryTimer = undefined;
  const n = ++deliverySeq;
  delivery.set({ n, id, who: agentById(id)?.worktree ?? "", state: "sending" });
  return n;
}
function deliveryDone(n: number) {
  const d = delivery();
  if (!d || d.n !== n) return;
  delivery.set({ ...d, state: "done" });
  deliveryTimer = setTimeout(() => {
    if (delivery()?.n === n) delivery.set(null);
  }, DELIVERED_MS);
}
function deliveryFailed(n: number) {
  if (delivery()?.n === n) delivery.set(null);
}

/** 回答一张卡片:先出队、显示「已允许 · 撤回」,2 秒后才真正发出。
 *  `onSent` 在真正发出时调(终端页用它往终端里按那个数字)。 */
export function answerWithUndo(id: string, label: string, verb: string, onSent?: () => void, key?: string) {
  commitPending(); // 上一张还在等撤回:先让它发出去
  // 上一张的「已送到」不用再显示,新的撤回条直接盖上去(没送到照样会弹提示)
  delivery.set(null);
  queue.update((q) => q.filter((x) => x !== id));
  pending.set({ id, label, verb, key, fp: key ? agentById(id)?.ask?.fp : undefined });
  pendingSent = onSent;
  pendingTimer = setTimeout(commitPending, UNDO_MS);
}
let pendingSent: (() => void) | undefined;

/** 撤回:卡片回到最前面,什么都没发出去。 */
export function undoPending() {
  const p = pending();
  if (!p) return;
  if (pendingTimer) clearTimeout(pendingTimer);
  pendingTimer = undefined;
  pendingSent = undefined;
  batch(() => {
    pending.set(null);
    queue.update((q) => [p.id, ...q.filter((x) => x !== p.id)]);
  });
}

function commitPending() {
  const p = pending();
  if (!p) return;
  if (pendingTimer) clearTimeout(pendingTimer);
  pendingTimer = undefined;
  const sent = pendingSent;
  pendingSent = undefined;
  pending.set(null);
  const remote = isRemote() && !!p.key;
  const n = deliveryStart(p.id);
  if (remote) markAnswered(p.id);
  answer(p.id, p.label);
  if (remote) sendRemote(p.id, p.key!, p.fp, n);
  else {
    // 演示 / 终端里直接按键:没有回执,当场算送到
    sent?.();
    setTimeout(() => deliveryDone(n), 150);
  }
}

// ───────── 真连电脑 ─────────
/** 真正往电脑发回答的函数(boot 接上)。失败抛错,带 status。 */
let remoteSend: ((id: string, key: string, fp?: PendingAnswer["fp"]) => Promise<void>) | undefined;
export function setRemoteSender(fn: typeof remoteSend) {
  remoteSend = fn;
}
/** 回答失败时让 boot 重新对一遍状态、并弹提示(`who` 是哪一张,连着答几张时提示要点名)。 */
let remoteFailed: ((id: string, status: number, code: string | undefined, who: string) => void) | undefined;
export function setRemoteFailure(fn: typeof remoteFailed) {
  remoteFailed = fn;
}
/** 刚回答过的:电脑那边状态还没变过来之前,别让这张卡又冒出来。id → 过期时间 + 当时的内容签名。 */
const answered = new Map<string, { until: number; sig?: string }>();

function markAnswered(id: string) {
  answered.set(id, { until: Date.now() + 8000, sig: agentById(id)?.ask?.sig });
}

function sendRemote(id: string, key: string, fp: PendingAnswer["fp"] | undefined, n: number) {
  const who = delivery()?.n === n ? delivery()!.who : (agentById(id)?.worktree ?? "");
  if (!remoteSend) return deliveryFailed(n);
  remoteSend(id, key, fp).then(
    () => deliveryDone(n),
    (e: { status?: number; code?: string }) => {
      deliveryFailed(n);
      answered.delete(id);
      remoteFailed?.(id, e?.status ?? 0, e?.code, who);
      reconcileQueue();
    },
  );
}

/** 按当前 agents 对一遍队列:不再等的出队,新在等的按等得久的在前排到后面,原有顺序不动。 */
function reconcileQueue() {
  const t = Date.now();
  const waitingNow = [...agents(), ...delegates()].filter((a) => {
    if (!a.ask) return false;
    const hold = answered.get(a.id);
    if (hold) {
      if (hold.until > t && hold.sig === a.ask.sig) return false;
      answered.delete(a.id);
    }
    return true;
  });
  const ids = new Set(waitingNow.map((a) => a.id));
  const p = pending();
  queue.update((q) => {
    const kept = q.filter((id) => ids.has(id));
    const fresh = waitingNow
      .filter((a) => !kept.includes(a.id) && a.id !== p?.id)
      .sort((x, y) => (x.ask!.since ?? 0) - (y.ask!.since ?? 0))
      .map((a) => a.id);
    return kept.length === q.length && fresh.length === 0 ? q : [...kept, ...fresh];
  });
}

/** 桌面推来新的 agents(和待批准的委派卡片):换掉列表、对一遍队列。
 *  电脑上处理掉的委派卡片下一份里就没了,手机上的卡跟着出队。 */
export function applyRemote(list: Agent[], dels: Agent[] = []) {
  batch(() => {
    agents.set(list);
    delegates.set(dels);
    // 占位:会话报来了、或等太久了就不要了(已经打开的对话页靠 agentById 按标签找到真会话)
    const now = Date.now();
    if (started().length) started.set(started().filter((p) => now - p.at < STARTED_TTL_MS && !list.some((a) => a.tab === p.tab)));
    reconcileQueue();
  });
}

// ───────── 新开任务(mobile.md 1b)─────────
/** 电脑上能新开任务的线 / 装了的 agent(null = 电脑太旧,不显示入口)。 */
const lines = signal<Line[]>([]);
const starters = signal<Starter[] | null>(null);
export const taskLines = () => lines();
export const taskStarters = () => starters();
export function applyLines(l: Line[], s: Starter[] | null) {
  batch(() => {
    lines.set(l);
    starters.set(s);
  });
}

/** 真正去电脑上开(boot 接上):返回新标签;失败抛 RemoteError(status / code)。 */
let taskStarter: ((path: string, agent: string, prompt: string, rid: string) => Promise<string>) | undefined;
export function setTaskStarter(fn: typeof taskStarter) {
  taskStarter = fn;
}

/** 新开一个任务,返回要打开的页面 id。真连:电脑开好标签后先放一个占位;演示:直接加一个在干活的。 */
export async function startTask(line: Line, agent: Starter, prompt: string, rid: string): Promise<string> {
  if (!isRemote() || !taskStarter) {
    const id = `${STARTED_PREFIX}demo-${rid}`;
    agents.update((list) => [
      { id, project: line.project, worktree: line.name, branch: line.branch, status: "working", doing: t().home.newSession(prompt), changes: [], tab: id, program: agent.id },
      ...list,
    ]);
    return id;
  }
  const tab = await taskStarter(line.path, agent.id, prompt, rid);
  const id = `${STARTED_PREFIX}${tab}`;
  if (!started().some((p) => p.id === id)) {
    started.update((l) => [
      { id, project: line.project, worktree: line.name, branch: line.branch, status: "working", doing: t().task.startingAgent(agent.name), changes: [], tab, program: agent.id, at: Date.now() },
      ...l,
    ]);
  }
  return id;
}

/** 演示:灌假数据。 */
export function enterDemo() {
  resetAll();
}

/** 回到「没数据」(引导页、断开)。 */
export function clearAgents() {
  batch(() => {
    agents.set([]);
    delegates.set([]);
    started.set([]);
    lines.set([]);
    starters.set(null);
    queue.set([]);
    pending.set(null);
    delivery.set(null);
    answered.clear();
    setCachedAt(0);
  });
}

/** 用户滑走过一次之后,「滑走 = 先放一放」的提示就不再显示。 */
const swiped = signal(false);
export const hasSwiped = () => swiped();

/** 点通知进来:把那一张挪到最前面。 */
export function bringToFront(id: string) {
  queue.update((q) => (q.includes(id) ? [id, ...q.filter((x) => x !== id)] : q));
}

/** 真正发出回答:agent 变成「在干活」,卡片出队。 */
function answer(id: string, optionLabel: string) {
  batch(() => {
    queue.update((q) => q.filter((x) => x !== id));
    agents.update((list) =>
      list.map((a) =>
        a.id === id
          ? { ...a, status: "working" as const, ask: undefined, doing: isRemote() ? t().home.gotAnswer : t().home.continuing(optionLabel) }
          : a,
      ),
    );
    // 委派卡片批准 / 拒绝后就没了(电脑那份随后也会去掉)
    delegates.update((list) => list.filter((a) => a.id !== id));
    handled.update((n) => n + 1);
  });
}

/** 先放一放:挪到队尾,不回答。 */
export function later(id: string) {
  swiped.set(true);
  queue.update((q) => (q.length > 1 ? [...q.filter((x) => x !== id), id] : q));
}

/** 在改同一个文件的两个里,给其中一个留话,让它先等等。 */
export function askToWait(conflictId: string, agentId: string) {
  notes.update((n) => ({ ...n, [conflictId]: agentId }));
  agents.update((list) =>
    list.map((a) =>
      a.id === agentId ? { ...a, relation: { kind: "note" as const, text: t().home.waitNote("session.ts") } } : a,
    ),
  );
}

/** 设置里的「重来一遍」:恢复全部假数据。 */
export function resetAll() {
  if (pendingTimer) clearTimeout(pendingTimer);
  pendingTimer = undefined;
  pendingSent = undefined;
  batch(() => {
    agents.set(AGENTS);
    delegates.set(DEMO_DELEGATES);
    queue.set([...AGENTS, ...DEMO_DELEGATES].filter((a) => a.ask).map((a) => a.id));
    handled.set(0);
    notes.set({});
    pending.set(null);
    delivery.set(null);
    swiped.set(false);
    started.set([]);
    lines.set(demoLines());
    starters.set([
      { id: "claude", name: "Claude Code" },
      { id: "codex", name: "Codex" },
    ]);
  });
}

/** 演示:每个项目的主目录 + 假 agent 所在的线(越靠前越「最近」)。 */
function demoLines(): Line[] {
  const now = Math.floor(Date.now() / 1000);
  const out: Line[] = PROJECTS.map((p) => ({ path: `/demo/${p}`, project: p, name: p, branch: "main", main: true, activeAt: 0, status: "idle" as const }));
  AGENTS.forEach((a, i) => {
    if (out.some((l) => l.project === a.project && l.name === a.worktree)) return;
    out.push({ path: `/demo/${a.project}/${a.worktree}`, project: a.project, name: a.worktree, branch: a.branch, main: false, activeAt: now - i * 1800, status: a.status });
  });
  return out;
}
