// 对话页(todo B15):读电脑上 Claude Code 的会话记录,按聊天排版。
// 你的话在右边;回答整段出现(会话记录写完一段才落盘);连续的思考 / 工具调用折成一张「工作日志」卡;问你的选择题单独成卡。
// 底部:状态条(在想 / 正在运行 xxx / 等你授权)、模式(点一下 = ⇧Tab)、命令(/compact …)、附图、发送 / 长按停下。
// 原始终端在右上角(中继下提示耗流量)。
import { cleanup, createMotion, effect, List, Picker, Scroll, signal, Text, View, windowSize } from "nsh";
import { Button, Input, NavPage, Sheet, TextView } from "nsh/base";
import { t } from "../i18n";
import { nav } from "../nav";
import { agentById } from "../store";
import { closeConvo, openConvo } from "../remote/boot";
import { type Ev, sayError } from "../remote/convo";
import { connRoute, isRemote } from "../source";
import { type ConvoSource, DemoConvo } from "../ui/chat-demo";
import { Icon, IconBtn, PageHeader } from "../ui/kit";
import { toast } from "../ui/toast";
import { preloadTerminal } from "./lazy";

type ToolEv = Extract<Ev, { k: "tool" }>;
type EndEv = Extract<Ev, { k: "end" }>;

/** 一行要画的东西。 */
type Block =
  | { kind: "user"; key: string; text: string; images: number; queued: boolean }
  | { kind: "pending"; key: string; text: string; images: number; failed: boolean; err?: string; cid: string }
  | { kind: "text"; key: string; md: string }
  | { kind: "log"; key: string; steps: { t: ToolEv; end?: EndEv }[]; thinkMs: number; start: string; end: string }
  | { kind: "ask"; key: string; t: ToolEv; end?: EndEv }
  | { kind: "turn"; key: string; ms: number }
  | { kind: "notice"; key: string; what: string; text?: string };

function dur(ms: number) {
  const s = Math.round(ms / 1000);
  const c = t().chat;
  if (s < 60) return c.durSec(s);
  const m = Math.floor(s / 60);
  if (m < 60) return s % 60 ? c.durMinSec(m, s % 60) : c.durMin(m);
  return c.durHourMin(Math.floor(m / 60), m % 60);
}

const verb = (tool: string) => t().chat.verbs[tool] ?? tool;

const modeName = (m: string) => t().chat.modes[m] ?? "—";

/** 内置命令(Claude Code 自带的;会话里的技能由电脑从会话记录读出来,接在后面)。 */
const commands = (): { cmd: string; desc: string }[] => [
  { cmd: "/compact", desc: t().chat.cmdCompact },
  { cmd: "/clear", desc: t().chat.cmdClear },
];

/** 事件 → 行:工具结果对回调用;连续的思考 / 工具折成一张卡。 */
function toBlocks(evs: Ev[]): Block[] {
  const ends = new Map<string, EndEv>();
  for (const e of evs) if (e.k === "end") ends.set(e.call, e);
  const out: Block[] = [];
  let log: Extract<Block, { kind: "log" }> | undefined;
  const flush = () => {
    if (log) out.push(log);
    log = undefined;
  };
  for (const e of evs) {
    if (e.k === "think" || (e.k === "tool" && e.tool !== "AskUserQuestion")) {
      if (!log) log = { kind: "log", key: `log-${e.id}`, steps: [], thinkMs: 0, start: e.ts, end: e.ts };
      if (e.k === "think") log.thinkMs += e.ms;
      else {
        const end = ends.get(e.call);
        log.steps.push({ t: e, end });
        if (end && end.ts > log.end) log.end = end.ts;
      }
      if (e.ts > log.end) log.end = e.ts;
      continue;
    }
    if (e.k === "end") continue;
    flush();
    switch (e.k) {
      case "user":
        out.push({ kind: "user", key: e.id, text: e.text, images: e.images, queued: e.queued });
        break;
      case "text":
        out.push({ kind: "text", key: e.id, md: e.md });
        break;
      case "tool":
        out.push({ kind: "ask", key: e.id, t: e, end: ends.get(e.call) });
        break;
      case "turn":
        out.push({ kind: "turn", key: e.id, ms: e.ms });
        break;
      case "notice":
        out.push({ kind: "notice", key: e.id, what: e.what, text: e.text });
        break;
    }
  }
  flush();
  return out;
}

export function ChatPage(props: { id: string }) {
  const agent = () => agentById(props.id);
  // 右上角就是终端:先在后台把终端页的代码取好(网页版按需下载),点的时候是现成的
  void preloadTerminal().catch(() => {});
  const src: ConvoSource | undefined = isRemote() ? openConvo(agent()?.tab ?? "") : new DemoConvo();
  cleanup(() => {
    if (src && isRemote()) closeConvo(src as never);
    else src?.dispose();
  });
  const text = signal("");
  const files = signal<File[]>([]);
  const height = signal(44);
  const cmdsOpen = signal(false);
  /** 展开着的工作日志卡 / 步骤(行会被复用,开合状态放这里) */
  const open = signal<Set<string>>(new Set());
  const toggle = (k: string) => {
    const s = new Set(open());
    if (s.has(k)) s.delete(k);
    else s.add(k);
    open.set(s);
  };
  // 状态条上的用时每秒走一下(只在不空闲时)
  const now = signal(Math.floor(Date.now() / 1000));
  const timer = setInterval(() => {
    if (src?.status()?.phase !== "idle") now.set(Math.floor(Date.now() / 1000));
  }, 1000);
  cleanup(() => clearInterval(timer));

  const blocks = (): Block[] => {
    if (!src) return [];
    const b = toBlocks(src.events());
    for (const p of src.pending()) b.push({ kind: "pending", key: `p-${p.cid}`, text: p.text, images: p.images, failed: p.state === "failed", err: p.err, cid: p.cid });
    return b;
  };
  const busy = () => {
    const p = src?.status()?.phase;
    return p === "working" || p === "tool";
  };
  /** 正在跑、还没结果的工具(状态条上写出来) */
  const running = (): ToolEv | undefined => {
    const evs = src?.events() ?? [];
    const done = new Set(evs.filter((e) => e.k === "end").map((e) => (e as EndEv).call));
    return [...evs].reverse().find((e): e is ToolEv => e.k === "tool" && !done.has(e.call));
  };
  const statusLine = (): { text: string; danger: boolean } | null => {
    const s = src?.status();
    if (!s) return null;
    const since = dur(Math.max(0, now() - s.since) * 1000);
    if (s.phase === "waiting") return { text: t().chat.statusWaiting, danger: true };
    if (s.phase === "exited") return { text: t().chat.statusExited, danger: true };
    if (!busy()) return null;
    const r = running();
    if (r && r.tool !== "AskUserQuestion") return { text: t().chat.statusRunning(verb(r.tool), r.title, since), danger: false };
    return { text: t().chat.statusThinking(since), danger: false };
  };
  const subtitle = () => {
    const s = src?.status();
    const a = agent();
    const c = t().chat;
    const phase = !s ? "" : s.phase === "waiting" ? c.phaseWaiting : busy() ? c.phaseWorking : s.phase === "exited" ? c.phaseExited : c.phaseIdle;
    return [a?.project, phase].filter(Boolean).join(" · ");
  };

  const send = () => {
    const msg = text().trim();
    const f = files();
    if (!src || (!msg && !f.length)) return;
    void src.say(msg, f);
    text.set("");
    files.set([]);
    height.set(44);
  };
  const pickImages = async () => {
    try {
      const picked = await Picker.pickImages({ multiple: true, limit: 6, maxDimension: 2048, quality: 0.85 });
      files.set([...files(), ...picked.map((p) => p.file)].slice(0, 6));
    } catch {
      toast(t().chat.pickFailed, { icon: "triangle-alert" });
    }
  };
  const slowStart = signal(false);
  const slowTimer = setTimeout(() => slowStart.set(true), 30_000);
  cleanup(() => clearTimeout(slowTimer));
  const openTerminal = () => {
    if (connRoute() === "relay") toast(t().chat.relayCost, { icon: "triangle-alert", ms: 2600 });
    nav.push({ name: "terminal", id: props.id });
  };

  // 新内容来了、自己在底部时跟着到底(List 的 maintainVisibleContentPosition 负责);第一次进来滚到底
  let list: { scrollToEnd(o?: { animated?: boolean }): void } | undefined;
  let first = true;
  effect(() => {
    const n = blocks().length;
    if (n && first && list) {
      first = false;
      list.scrollToEnd({ animated: false });
    }
  });

  return (
    <NavPage title={agent()?.worktree ?? ""} headerVisible={false}>
      <View class="flex-1 bg-background pb-[env(keyboard-inset-height)]">
        <PageHeader
          back
          title={agent()?.worktree ?? t().chat.titleFallback}
          subtitle={subtitle()}
          right={<IconBtn icon="terminal" label={t().chat.openTermLabel} testID="chat-open-term" color="muted-foreground" onPress={openTerminal} />}
        />
        <If when={src?.state() === "none"}>
          <View class="flex-1 items-center justify-center px-10 gap-3">
            <Text testID="chat-none" class="text-center text-sm leading-6 text-muted-foreground">
              {t().chat.noRecord}
            </Text>
            <Button onPress={openTerminal} class="rounded-full bg-secondary px-4 py-2 active:opacity-80">
              <Text class="text-sm text-secondary-foreground">{t().chat.openTerminal}</Text>
            </Button>
          </View>
        </If>
        <If when={src?.state() !== "none"}>
          <List
            testID="chat-list"
            class="flex-1"
            contentClass="px-4 pt-3 pb-4"
            each={blocks()}
            keyExtractor={(b: Block) => b.key}
            estimatedItemSize={80}
            alignment="bottom"
            maintainVisibleContentPosition={{ autoscrollToBottomThreshold: 80 }}
            onLoadMoreAtStart={() => src?.loadBefore()}
            ref={(r: unknown) => (list = r as never)}
            header={
              <If when={src?.loadingBefore()}>
                <Text class="py-2 text-center text-xs text-muted-foreground">{t().chat.loadingEarlier}</Text>
              </If>
            }
            empty={
              <If
                when={src?.state() === "starting"}
                else={
                  <View class="flex-1 items-center justify-center py-20">
                    <Text class="text-sm text-muted-foreground">{src?.state() === "online" ? t().chat.empty : t().chat.connecting}</Text>
                  </View>
                }
              >
                {/* 刚从手机新开:等 Claude Code 起来(电脑那边一有会话记录就自动接上);30 秒还没起来多半卡在登录之类的提示上 */}
                <View testID="chat-starting" class="flex-1 items-center justify-center gap-3 py-20">
                  <View class="flex-row items-center gap-2">
                    <View class="size-2 rounded-full bg-ai" style={createMotion({ enter: "breathe" }).style} />
                    <Text class="text-sm text-ai">{t().task.startingAgent("Claude Code")}</Text>
                  </View>
                  <If when={slowStart()}>
                    <Button testID="chat-starting-term" onPress={openTerminal} class="flex-row items-center gap-1 active:opacity-60">
                      <Text class="text-sm text-muted-foreground">{t().task.notUpYet}</Text>
                      <Icon name="chevron-right" size={14} color="muted-foreground" />
                    </Button>
                  </If>
                </View>
              </If>
            }
          >
            {(b: () => Block) => <Row b={b()} open={open()} toggle={toggle} src={src} />}
          </List>
        </If>

        {/* 底部 */}
        <View class="border-t border-border bg-background px-3 pt-2 pb-[calc(env(safe-area-inset-bottom)+8px)] gap-2">
          <If when={statusLine()}>
            {(s) => (
              <View testID="chat-status" class={`flex-row items-center gap-2 self-start rounded-full px-3 py-1 ${s().danger ? "bg-danger/10" : "bg-ai/10"}`}>
                <Text class={`truncate text-xs ${s().danger ? "text-danger" : "text-ai"}`}>
                  {s().text}
                </Text>
              </View>
            )}
          </If>
          <View class="flex-row items-center gap-2">
            <Button testID="chat-mode" onPress={() => src?.key("shift-tab")} class="rounded-full border border-border px-3 py-1 active:bg-muted">
              <Text class="text-xs text-muted-foreground">{t().chat.mode(modeName(src?.status()?.mode ?? ""))}</Text>
            </Button>
            <Button testID="chat-cmds" onPress={() => cmdsOpen.set(true)} class="rounded-full border border-border px-3 py-1 active:bg-muted">
              <Text class="text-xs text-muted-foreground">/ {t().chat.commands}</Text>
            </Button>
            <If when={files().length > 0}>
              <Button onPress={() => files.set([])} class="flex-row items-center gap-1 rounded-full bg-muted px-3 py-1">
                <Icon name="image" size={14} color="muted-foreground" />
                <Text class="text-xs text-muted-foreground">{t().chat.imagesChip(files().length)}</Text>
              </Button>
            </If>
          </View>
          <View class="flex-row items-end gap-2">
            <IconBtn icon="image-plus" label={t().chat.attachLabel} testID="chat-attach" color="muted-foreground" onPress={() => void pickImages()} />
            <Input
              testID="chat-input"
              multiline
              value={text()}
              onChange={({ value }) => text.set(value)}
              onContentSizeChange={({ size }) => height.set(Math.min(160, Math.max(44, size.height + 20)))}
              placeholder={busy() ? t().chat.placeholderBusy : t().chat.placeholder}
              class="flex-1 rounded-[22px] border border-border bg-background px-4 py-2.5 text-base text-foreground"
              style={{ height: height() }}
            />
            <If
              when={busy() && !text().trim() && !files().length}
              else={
                <Button testID="chat-send" onPress={send} accessibilityLabel={t().chat.send} class="size-11 items-center justify-center rounded-full bg-primary active:opacity-80">
                  <Icon name="send" size={20} color="primary-foreground" />
                </Button>
              }
            >
              <View
                testID="chat-stop"
                accessibilityLabel={t().chat.holdToStop}
                onPress={() => toast(t().chat.holdToStopHint, { icon: "hand", ms: 2200 })}
                onLongPress={() => src?.key("esc")}
                class="size-11 items-center justify-center rounded-full border-2 border-warn active:opacity-80"
              >
                <Icon name="pause" size={18} color="warn" />
              </View>
            </If>
          </View>
        </View>
      </View>

      <Sheet
        open={cmdsOpen()}
        onOpenChange={(e) => (e.open ? undefined : cmdsOpen.set(false))}
        closeOnSwipe
        popupClass="rounded-t-3xl bg-card px-4 pt-3 pb-[calc(env(safe-area-inset-bottom)+12px)]"
        backdropClass="bg-scrim"
      >
        <View testID="chat-cmd-sheet" class="gap-1">
          <Text class="mb-2 text-sm font-semibold text-foreground">{t().chat.commands}</Text>
          <Scroll style={{ maxHeight: Math.round(windowSize().height * 0.6) }}>
          <Each of={[...commands(), ...(src?.skills() ?? []).map(([n, d]) => ({ cmd: `/${n}`, desc: d }))]} key={(c) => c.cmd}>
            {(c) => (
              <Button
                testID="chat-cmd"
                onPress={() => {
                  cmdsOpen.set(false);
                  void src?.say(c().cmd);
                }}
                class="flex-row items-center gap-3 rounded-xl px-3 py-3 active:bg-muted"
              >
                <Text class="font-mono text-sm text-foreground">{c().cmd}</Text>
                <Text class="flex-1 line-clamp-2 text-sm text-muted-foreground">{c().desc}</Text>
              </Button>
            )}
          </Each>
          </Scroll>
        </View>
      </Sheet>
    </NavPage>
  );
}

function Row(props: { b: Block; open: Set<string>; toggle: (k: string) => void; src: ConvoSource | undefined }) {
  const b = () => props.b;
  return (
    <View class="pb-3.5">
      <If when={b().kind === "user" || b().kind === "pending"}>
        <UserBubble b={b() as Extract<Block, { kind: "user" | "pending" }>} src={props.src} />
      </If>
      <If when={b().kind === "text"}>
        <TextView testID="chat-text" markdown={(b() as Extract<Block, { kind: "text" }>).md} selectable class="text-foreground" />
      </If>
      <If when={b().kind === "log"}>
        <LogCard b={b() as Extract<Block, { kind: "log" }>} open={props.open} toggle={props.toggle} />
      </If>
      <If when={b().kind === "ask"}>
        <AskCard b={b() as Extract<Block, { kind: "ask" }>} />
      </If>
      <If when={b().kind === "turn"}>
        <View class="flex-row items-center gap-2.5">
          <View class="h-px flex-1 bg-border" />
          <Text class="text-[11px] text-muted-foreground">{t().chat.turnTook(dur((b() as Extract<Block, { kind: "turn" }>).ms))}</Text>
          <View class="h-px flex-1 bg-border" />
        </View>
      </If>
      <If when={b().kind === "notice"}>
        <Notice b={b() as Extract<Block, { kind: "notice" }>} />
      </If>
    </View>
  );
}

function UserBubble(props: { b: Extract<Block, { kind: "user" | "pending" }>; src: ConvoSource | undefined }) {
  const b = () => props.b;
  const tag = () => {
    const x = b();
    if (x.kind === "pending") return x.failed ? t().chat.notSent(sayError(x.err)) : t().chat.sending;
    return x.queued ? t().chat.queued : "";
  };
  return (
    <View class="items-end">
      <If when={tag()}>
        <Text class={`mb-1 text-[11px] ${b().kind === "pending" && (b() as { failed: boolean }).failed ? "text-danger" : "text-muted-foreground"}`}>{tag()}</Text>
      </If>
      <View class={`max-w-[85%] rounded-[18px] rounded-br-md bg-muted px-3.5 py-2 ${b().kind === "pending" ? "opacity-70" : ""}`}>
        <Text class="text-[15px] leading-6 text-foreground">
          {b().text || t().chat.imageOnly}
        </Text>
      </View>
      <If when={b().images > 0}>
        <Text class="mt-1 text-xs text-muted-foreground">{t().chat.imagesAttached(b().images)}</Text>
      </If>
      <If when={b().kind === "pending" && (b() as { failed: boolean }).failed}>
        <View class="mt-1 flex-row gap-3">
          <Button onPress={() => props.src?.retryPending((b() as { cid: string }).cid)}>
            <Text class="text-xs text-ai">{t().chat.resend}</Text>
          </Button>
          <Button onPress={() => props.src?.dismissPending((b() as { cid: string }).cid)}>
            <Text class="text-xs text-muted-foreground">{t().chat.discard}</Text>
          </Button>
        </View>
      </If>
    </View>
  );
}

function LogCard(props: { b: Extract<Block, { kind: "log" }>; open: Set<string>; toggle: (k: string) => void }) {
  const b = () => props.b;
  const summary = () => {
    const x = b();
    const parts: string[] = [];
    const c = t().chat;
    if (x.steps.length) parts.push(c.stepsDone(x.steps.length));
    if (x.thinkMs >= 1000) parts.push(c.thoughtFor(dur(x.thinkMs)));
    else if (!x.steps.length) parts.push(c.thoughtBriefly);
    const span = Date.parse(x.end) - Date.parse(x.start);
    if (x.steps.length && span > 2000) parts.push(c.took(dur(span)));
    return parts.join(" · ");
  };
  const live = () => b().steps.some((s) => !s.end);
  const isOpen = () => props.open.has(b().key);
  return (
    <If
      when={b().steps.length > 0}
      else={<Text class="text-[13px] text-muted-foreground">{summary()}</Text>}
    >
      <View class="overflow-hidden rounded-xl border border-border">
        <Button testID="chat-log" onPress={() => props.toggle(b().key)} class="flex-row items-center gap-2 px-3 py-2.5 active:bg-muted">
          <Icon name="terminal" size={15} color={live() ? "ai" : "muted-foreground"} />
          <Text class={`flex-1 text-[13px] ${live() ? "text-ai" : "text-muted-foreground"}`}>
            {live() ? t().chat.workingSummary(summary()) : summary()}
          </Text>
          <Icon name={isOpen() ? "chevron-down" : "chevron-right"} size={14} color="muted-foreground" />
        </Button>
        <If when={isOpen()}>
          <View class="border-t border-border">
            <Each of={b().steps} key={(s) => s.t.id}>
              {(s) => <Step t={s().t} end={s().end} open={props.open} toggle={props.toggle} />}
            </Each>
          </View>
        </If>
      </View>
    </If>
  );
}

function Step(props: { t: ToolEv; end?: EndEv; open: Set<string>; toggle: (k: string) => void }) {
  const key = () => `step-${props.t.id}`;
  const st = () => (!props.end ? { s: t().chat.stepRunning, c: "text-ai" } : props.end.ok ? { s: "✓", c: "text-ok" } : { s: t().chat.stepFailed, c: "text-danger" });
  const hasDetail = () => (props.t.tool === "Bash" && !!props.t.detail) || !!props.end?.preview;
  return (
    <View class="border-b border-border last:border-b-0">
      <Button onPress={() => hasDetail() && props.toggle(key())} class="flex-row items-start gap-2 px-3 py-2 active:bg-muted">
        <View class="flex-1 flex-row flex-wrap">
          <Text class="mr-1.5 text-[13px] text-muted-foreground">{verb(props.t.tool)}</Text>
          <Text class="line-clamp-2 flex-1 text-[13px] text-foreground">
            {props.t.title}
          </Text>
        </View>
        <Text class={`text-xs ${st().c}`}>{st().s}</Text>
      </Button>
      <If when={props.open.has(key())}>
        <View class="mx-3 mb-2.5 gap-1.5">
          <If when={props.t.tool === "Bash" && props.t.detail}>
            <Text class="rounded-lg bg-muted px-2.5 py-2 font-mono text-[11.5px] leading-5 text-muted-foreground">
              $ {props.t.detail}
            </Text>
          </If>
          <If when={props.end?.preview}>
            <Text class="rounded-lg bg-muted px-2.5 py-2 font-mono text-[11.5px] leading-5 text-muted-foreground">
              {props.end!.preview}
            </Text>
          </If>
          <If when={(props.end?.lines ?? 0) > 6}>
            <Text class="text-xs text-muted-foreground">{t().chat.moreLines(props.end!.lines)}</Text>
          </If>
        </View>
      </If>
    </View>
  );
}

function AskCard(props: { b: Extract<Block, { kind: "ask" }> }) {
  const b = () => props.b;
  const done = () => !!b().end;
  const answerOf = (q: string, i: number) => {
    const ans = b().end?.ans;
    if (!ans) return undefined;
    return (ans.find(([qq]) => qq === q) ?? ans[i])?.[1];
  };
  return (
    <View class="gap-2 rounded-2xl border border-border bg-card p-3">
      <View class="flex-row items-center gap-1.5">
        <View class={`size-1.5 rounded-full ${done() ? "bg-muted-foreground" : "bg-danger"}`} />
        <Text class="text-xs text-muted-foreground">{done() ? (b().end?.ok === false ? t().chat.askedUnanswered : t().chat.asked) : t().chat.askWaiting}</Text>
      </View>
      <Each of={b().t.q ?? []} key={(q) => q.q}>
        {(q, i) => (
          <View class="gap-1.5">
            <Text class="text-sm font-semibold text-foreground">{q().q}</Text>
            <Each of={q().o} key={(o) => o[0]}>
              {(o) => {
                const pick = () => answerOf(q().q, i()) === o()[0];
                return (
                  <View class={`rounded-lg border px-2.5 py-2 ${pick() ? "border-foreground" : "border-border"} bg-background`}>
                    <Text class="text-[13px] text-foreground">{pick() ? `✓ ${o()[0]}` : o()[0]}</Text>
                    <If when={o()[1]}>
                      <Text class="mt-0.5 text-xs text-muted-foreground">{o()[1]}</Text>
                    </If>
                  </View>
                );
              }}
            </Each>
            <If when={(() => { const a = answerOf(q().q, i()); return a && !q().o.some((o) => o[0] === a) ? a : undefined; })()}>
              {(a) => (
                <View class="rounded-lg border border-foreground bg-background px-2.5 py-2">
                  <Text class="text-[11px] text-muted-foreground">{t().chat.ownAnswer}</Text>
                  <Text class="text-[13px] text-foreground">{a()}</Text>
                </View>
              )}
            </If>
          </View>
        )}
      </Each>
    </View>
  );
}

function Notice(props: { b: Extract<Block, { kind: "notice" }> }) {
  const b = () => props.b;
  return (
    <If
      when={b().what === "recap"}
      else={
        <Text class="text-center text-[12.5px] text-muted-foreground">
          {b().what === "interrupted" ? t().chat.interrupted : t().chat.bgDone((b().text ?? "").replace(/^Agent "(.*)" finished$/, (_, name: string) => t().chat.subagentDone(name)))}
        </Text>
      }
    >
      <View class="rounded-xl bg-muted px-3 py-2.5">
        <Text class="mb-0.5 text-xs font-semibold text-foreground">{t().chat.whileAway}</Text>
        <Text class="text-[13px] leading-5 text-muted-foreground">{b().text}</Text>
      </View>
    </If>
  );
}
