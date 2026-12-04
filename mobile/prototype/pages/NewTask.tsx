// 新任务(B19 第 5 步 / mobile.md 1b):在电脑上的某条线开一个 agent 干活。
// 打开就能写:「在哪做」「用哪个」都已经替你选好(newtask.ts 的规则),最少的路径是「写一句话 → 开工」。
// 手机就是人在点,电脑不再弹批准;开好后直接进对话页(Claude Code)或终端页(别的 agent)。
import { effect, List, signal, Storage, Text, View, windowSize } from "nsh";
import { Button, Input, Sheet } from "nsh/base";
import { t } from "../i18n";
import { nav } from "../nav";
import { pageFor } from "./open";
import { groupLines, matchLines, newRid, pickDefault, pickStarter, recentLines } from "../newtask";
import type { Line, Starter } from "../remote/map";
import { isRemote, linkOk, nowSec } from "../source";
import { startTask, taskLines, taskStarters } from "../store";
import { Btn, Icon, StatusDot } from "../ui/kit";
import { trackOverlay } from "../ui/overlay";

const LAST_KEY = "gtree.task.last";
const DRAFT_KEY = "gtree.task.draft";

/** 这台手机上次用的线和 agent、没发出去的那句话(存在手机本地;读不到就当没有)。 */
const last = signal<{ path?: string; agent?: string }>({});
const draft = signal("");
let loaded = false;
async function loadPrefs() {
  if (loaded) return;
  loaded = true;
  try {
    const v = JSON.parse((await Storage.getItem(LAST_KEY)) ?? "{}");
    if (v && typeof v === "object") last.set({ path: typeof v.path === "string" ? v.path : undefined, agent: typeof v.agent === "string" ? v.agent : undefined });
  } catch {
    /* 没存过 */
  }
  try {
    const d = await Storage.getItem(DRAFT_KEY);
    if (typeof d === "string" && !draft()) draft.set(d);
  } catch {
    /* 没存过 */
  }
}
function saveDraft(v: string) {
  draft.set(v);
  void Storage.setItem(DRAFT_KEY, v).catch(() => {});
}

/** 能不能新开任务:电脑够新(给了 starters)。 */
export const canStartTask = () => !isRemote() || taskStarters() !== null;

export function NewTaskSheet(props: { open: boolean; onClose: () => void }) {
  trackOverlay(() => props.open, props.onClose);
  return (
    <Sheet
      open={props.open}
      onOpenChange={(e) => (e.open ? undefined : props.onClose())}
      closeOnSwipe
      popupClass="rounded-t-3xl bg-card px-5 pt-3 pb-[calc(env(safe-area-inset-bottom)+16px)]"
      backdropClass="bg-scrim"
    >
      <Body open={props.open} onClose={props.onClose} />
    </Sheet>
  );
}

function ago(at: number): string {
  const s = Math.max(0, nowSec() - at);
  const c = t().common;
  if (s < 60) return c.justNow;
  if (s < 3600) return c.minutesAgo(Math.floor(s / 60));
  if (s < 48 * 3600) return c.hoursAgo(Math.floor(s / 3600));
  const d = new Date(at * 1000);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

/** 一条线的第二行:项目 · 分支 · 状态或「多久前有动静」。 */
function lineSub(l: Line): string {
  const parts = [l.main ? `${l.project} · ${t().task.mainLine}` : l.project];
  if (l.branch && l.branch !== l.name) parts.push(l.branch);
  if (l.status === "waiting") parts.push(t().task.waiting);
  else if (l.status === "working") parts.push(t().task.working);
  else if (l.activeAt > 0) parts.push(t().task.activeAgo(ago(l.activeAt)));
  return parts.join(" · ");
}

function Body(props: { open: boolean; onClose: () => void }) {
  void loadPrefs();
  const view = signal<"form" | "pick">("form");
  const chosenPath = signal<string | null>(null);
  const chosenAgent = signal<string | null>(null);
  const busy = signal(false);
  const err = signal("");
  // 同一次填写的重发(超时后再点)电脑只开一个;改了内容就换一个
  let rid = newRid();
  const touched = () => {
    rid = newRid();
    err.set("");
  };

  // 每次打开都从面板开始、重新按当时的情况选默认的线(上次手动选的不留)
  effect(() => {
    if (props.open) {
      view.set("form");
      chosenPath.set(null);
      chosenAgent.set(null);
      err.set("");
    }
  });

  const lines = () => taskLines();
  const line = (): Line | undefined => {
    const p = chosenPath();
    return (p ? lines().find((l) => l.path === p) : undefined) ?? pickDefault(lines(), last().path);
  };
  const starters = (): Starter[] => taskStarters() ?? [];
  const agent = (): Starter | undefined => {
    const a = chosenAgent();
    return (a ? starters().find((s) => s.id === a) : undefined) ?? pickStarter(starters(), last().agent);
  };
  const online = () => linkOk();
  const ready = () => !!draft().trim() && !!line() && !!agent() && online() && !busy();

  const go = async () => {
    const l = line();
    const a = agent();
    const prompt = draft().trim();
    if (!l || !a || !prompt || busy()) return;
    busy.set(true);
    err.set("");
    try {
      const id = await startTask(l, a, prompt, rid);
      last.set({ path: l.path, agent: a.id });
      void Storage.setItem(LAST_KEY, JSON.stringify(last())).catch(() => {});
      saveDraft("");
      rid = newRid();
      props.onClose();
      // 对话视图只认 Claude Code;别的 agent 进终端页
      nav.push({ name: pageFor({ program: a.id }), id });
    } catch (e) {
      const { status, code, message } = (e ?? {}) as { status?: number; code?: string; message?: string };
      const s = t().task;
      if (status === 404 && code === "no_worktree") {
        chosenPath.set(null);
        err.set(s.gone);
        view.set("pick");
      } else if (status === 403 && code === "task_disabled") err.set(s.disabled);
      else if (status === 422 && code === "no_agent") err.set(s.noAgent(a.name));
      else if (status === 503 && code === "offline") err.set(s.offline);
      else if (status === 503 && message) err.set(s.failed(message));
      else err.set(s.noReply);
    } finally {
      busy.set(false);
    }
  };

  return (
    <View testID="new-task" style={{ height: Math.min(windowSize().height * 0.82, 640) }}>
      <View class="mb-3 h-1 w-10 self-center rounded-full bg-border" />
      <If when={view() === "pick"} else={<Form />}>
        <Picker
          current={line()?.path}
          onPick={(l) => {
            chosenPath.set(l.path);
            touched();
            view.set("form");
          }}
          onBack={() => view.set("form")}
          note={err()}
        />
      </If>
    </View>
  );

  function Form() {
    return (
      <View class="flex-1 gap-4">
        <View class="flex-row items-center">
          <Text class="flex-1 text-lg font-bold text-foreground">{t().task.title}</Text>
          <Button testID="task-cancel" onPress={props.onClose} class="px-2 py-1 active:opacity-60">
            <Text class="text-base text-muted-foreground">{t().common.cancel}</Text>
          </Button>
        </View>
        <Input
          testID="task-prompt"
          multiline
          autoFocus
          value={draft()}
          onChange={({ value }) => {
            saveDraft(value);
            touched();
          }}
          placeholder={t().task.placeholder}
          class="rounded-(--radius) border border-border bg-background px-4 py-3 text-base text-foreground"
          style={{ height: 128 }}
        />
        <If when={lines().length > 0} else={<Text class="text-sm text-muted-foreground">{t().task.noProjects}</Text>}>
          <View class="gap-1.5">
            <Text class="text-xs font-semibold text-muted-foreground">{t().task.where}</Text>
            <Button
              testID="task-where"
              onPress={() => view.set("pick")}
              class="flex-row items-center gap-3 rounded-(--radius) border border-border px-4 py-3 active:bg-muted"
            >
              <View class="flex-1 gap-0.5">
                <Text class="truncate text-base font-semibold text-foreground">{line()?.name ?? ""}</Text>
                <Text class="truncate text-xs text-muted-foreground">{line() ? lineSub(line()!) : ""}</Text>
              </View>
              <Icon name="chevron-right" size={18} color="muted-foreground" />
            </Button>
            <If when={line() && line()!.status !== "idle"}>
              <View testID="task-busy" class="flex-row items-start gap-1.5">
                <Icon name="triangle-alert" size={14} color="warn" />
                <Text class="flex-1 text-xs leading-5 text-warn">{t().task.busyWarn}</Text>
              </View>
            </If>
          </View>
        </If>
        {/* 只装了一个就不用选 */}
        <If when={starters().length > 1}>
          <View class="flex-row items-center gap-3">
            <Text class="text-xs font-semibold text-muted-foreground">{t().task.use}</Text>
            <View class="flex-1 flex-row flex-wrap gap-2">
              <Each of={starters()} key={(s) => s.id}>
                {(s) => (
                  <Button
                    testID={`task-agent-${s().id}`}
                    onPress={() => {
                      chosenAgent.set(s().id);
                      touched();
                    }}
                    class={`rounded-full border px-3 py-1.5 ${agent()?.id === s().id ? "border-primary bg-primary" : "border-border active:bg-muted"}`}
                  >
                    <Text class={`text-sm ${agent()?.id === s().id ? "text-primary-foreground" : "text-foreground"}`}>{s().name}</Text>
                  </Button>
                )}
              </Each>
            </View>
          </View>
        </If>
        <View class="flex-1" />
        <If when={!online()}>
          <Text testID="task-offline" class="text-center text-sm text-muted-foreground">{t().task.offline}</Text>
        </If>
        <If when={err()}>
          <Text testID="task-error" class="text-center text-sm leading-5 text-danger">{err()}</Text>
        </If>
        <If when={isRemote() && starters().length === 0}>
          <Text class="text-center text-sm text-muted-foreground">{t().task.noAgent("Claude Code")}</Text>
        </If>
        <Btn testID="task-start" tone="primary" size="lg" label={busy() ? t().task.starting : t().task.start} disabled={!ready()} onPress={() => void go()} />
      </View>
    );
  }
}

type Item = { kind: "head"; key: string; text: string; project?: string; count?: number; open?: boolean } | { kind: "line"; key: string; line: Line };

function Picker(props: { current?: string; onPick: (l: Line) => void; onBack: () => void; note: string }) {
  const q = signal("");
  // 只展开选中那条所在的项目,其余收起只显示条数(项目多了不变成一长串)
  const open = signal<Set<string>>(new Set([taskLines().find((l) => l.path === props.current)?.project ?? ""]));
  const toggle = (p: string) => {
    const s = new Set(open());
    if (s.has(p)) s.delete(p);
    else s.add(p);
    open.set(s);
  };
  const items = (): Item[] => {
    const all = taskLines();
    if (q().trim()) return matchLines(all, q()).map((l) => ({ kind: "line" as const, key: `q:${l.path}`, line: l }));
    const out: Item[] = [];
    const recent = recentLines(all);
    if (recent.length) {
      out.push({ kind: "head", key: "h:recent", text: t().task.recent });
      for (const l of recent) out.push({ kind: "line", key: `r:${l.path}`, line: l });
    }
    for (const g of groupLines(all)) {
      const isOpen = open().has(g.project);
      out.push({ kind: "head", key: `p:${g.project}`, text: g.project, project: g.project, count: g.lines.length, open: isOpen });
      if (isOpen) for (const l of g.lines) out.push({ kind: "line", key: `l:${l.path}`, line: l });
    }
    return out;
  };
  return (
    <View class="flex-1 gap-3">
      <View class="flex-row items-center gap-1">
        <Button testID="task-pick-back" onPress={props.onBack} class="size-10 items-center justify-center rounded-full active:bg-muted">
          <Icon name="chevron-left" size={22} />
        </Button>
        <Text class="text-lg font-bold text-foreground">{t().task.where}</Text>
      </View>
      <If when={props.note}>
        <Text class="text-sm text-danger">{props.note}</Text>
      </If>
      <View class="flex-row items-center gap-2 rounded-(--radius) border border-border px-3">
        <Icon name="search" size={16} color="muted-foreground" />
        <Input testID="task-search" value={q()} onChange={({ value }) => q.set(value)} placeholder={t().task.search} class="h-10 flex-1 text-base text-foreground" />
      </View>
      <List
        testID="task-lines"
        class="flex-1"
        each={items()}
        keyExtractor={(it: Item) => it.key}
        estimatedItemSize={56}
        empty={<Text class="py-10 text-center text-sm text-muted-foreground">{taskLines().length ? t().task.noMatch : t().task.noProjects}</Text>}
      >
        {(it: () => Item) => {
          const v = it();
          if (v.kind === "head") {
            if (!v.project) return <Text class="px-1 pb-1 pt-3 text-xs font-semibold text-muted-foreground">{v.text}</Text>;
            return (
              <Button testID={`task-proj-${v.project}`} onPress={() => toggle(v.project!)} class="flex-row items-center gap-2 px-1 pb-1 pt-4 active:opacity-60">
                <Text class="flex-1 truncate text-xs font-semibold text-muted-foreground">{`${v.text} (${v.count})`}</Text>
                <View style={{ rotate: v.open ? 0 : -90 }} class="transition-transform duration-200">
                  <Icon name="chevron-down" size={14} color="muted-foreground" />
                </View>
              </Button>
            );
          }
          const l = v.line;
          return (
            <Button testID={`task-line-${l.name}`} onPress={() => props.onPick(l)} class="flex-row items-center gap-3 rounded-(--radius) px-3 py-2.5 active:bg-muted">
              {/* 状态点的位置总是留着,有点没点的行文字对齐 */}
              <View class="w-2 items-center">
                <If when={l.status !== "idle"}>
                  <StatusDot status={l.status} />
                </If>
              </View>
              <View class="flex-1 gap-0.5">
                <Text class="truncate text-base text-foreground">{l.name}</Text>
                <Text class="truncate text-xs text-muted-foreground">{lineSub(l)}</Text>
              </View>
              <If when={l.path === props.current}>
                <Icon name="check" size={18} color="primary" />
              </If>
            </Button>
          );
        }}
      </List>
    </View>
  );
}
