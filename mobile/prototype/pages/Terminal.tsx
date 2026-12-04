// 终端详情:真终端(xterm.js 跑在 WebView 里,见 ui/terminal/Terminal.tsx),接在一条假的连接上
// (ui/terminal/fakeSession.ts 模拟桌面 PTY 里的 Claude Code)。
// 「精简」:路径画下划线、点了打开改动(图片路径打开看图器);它在等你选时,菜单变成原生选项面板(选了等于在终端里按那个数字)。
// 「完整」:只有终端本身。快捷键条、长按「选择文本」都在网页里,贴着键盘。
// 「写一段」:快捷键条上的按钮呼出底部面板,原生多行输入(能用语音、能改中间的字),发送时按括号粘贴写进终端再回车。
import { cleanup, createMotion, keyboardFrame, signal, Text, View, windowSize } from "nsh";
import { Button, Input, NavPage, Sheet } from "nsh/base";
import type { InputRef } from "nsh";
import type { Agent } from "../data";
import { isImagePath } from "../images";
import { nav } from "../nav";
import { agentById, answerNow, answerWithUndo, deliveryState, pendingAnswer, undoPending } from "../store";
import { AnswerButtons, createArming, DeliveryBar, UndoBar, verbFor } from "../ui/answer";
import { viewerOpen } from "../ui/image-viewer";
import { Btn, Icon, IconBtn, PageHeader, statusLabel } from "../ui/kit";
import { closeTerm, openRemotePath, openTerm } from "../remote/boot";
import type { RemoteTerm } from "../remote/term";
import { trackOverlay } from "../ui/overlay";
import { connState, isRemote } from "../source";
import { FakeClaudeSession } from "../ui/terminal/fakeSession";
import { Terminal, type TerminalHandle } from "../ui/terminal/Terminal";
import { toast } from "../ui/toast";
import { t } from "../i18n";
import { openImagePath, sendPhotos } from "./pictures";

export function TerminalPage(props: { id: string }) {
  const agent = () => agentById(props.id);
  const raw = signal(false);
  const waiting = signal(!!agentById(props.id)?.ask);
  const composeOpen = signal(false);
  let term: TerminalHandle | undefined;
  const remote = isRemote();

  // 真连:接桌面的 WS /api/term/<tab>;离开这页发 release。演示:一条假的会话
  let rterm: RemoteTerm | undefined;
  let session: FakeClaudeSession | undefined;
  if (remote) {
    const tab = agentById(props.id)?.tab;
    rterm = tab ? openTerm(tab) : undefined;
    cleanup(() => rterm && closeTerm(rterm));
  } else {
    session = new FakeClaudeSession({
      agent: agentById(props.id)!,
      onAnswer: (_i, label) => {
        waiting.set(false);
        // 在终端里直接按了数字(完整模式):立刻算回答。面板里点的走撤回条,发出时这里已经没有 ask 了
        if (agentById(props.id)?.ask && pendingAnswer()?.id !== props.id) answerNow(props.id, label);
      },
      log: (msg) => console.log(`[term ${props.id}] ${msg}`),
    });
    cleanup(() => session?.dispose());
  }
  const conn = (rterm ?? session)!;
  // 选项面板:演示里按「是否还在等」,真连时直接看桌面的状态(按键走 /api/answer,没有选项的问题要在终端里自己答)
  const panelAsk = () => {
    const ask = agent()?.ask;
    if (!ask) return undefined;
    if (remote) return ask.options.length > 0 ? ask : undefined;
    return waiting() ? ask : undefined;
  };

  if (remote && !rterm) {
    return (
      <NavPage title="" headerVisible={false}>
        <View class="flex-1 bg-background">
          <PageHeader back title={agent()?.worktree ?? t().term.title} subtitle={agent()?.project} />
          <View class="flex-1 items-center justify-center px-10">
            <Text testID="no-term" class="text-center text-sm leading-6 text-muted-foreground">
              {t().term.notInGtree}
            </Text>
          </View>
        </View>
      </NavPage>
    );
  }

  // 在最前面:导航栈顶是这一页,且没有看图器 / 写一段面板盖着
  const onTop = () => {
    const top = nav.routes().at(-1);
    return top?.name === "terminal" && top.id === props.id && !viewerOpen() && !composeOpen();
  };

  return (
    <NavPage title={agent()?.worktree ?? ""} headerVisible={false}>
      <View class="flex-1 bg-term pb-[env(keyboard-inset-height)]">
        <PageHeader
          back
          title={agent()?.worktree ?? ""}
          // 列表里已经没有它(电脑上关了这个标签 / gtree 重启过):别显示成「undefined · 空闲」
          subtitle={agent() ? `${agent()!.project} · ${statusLabel[agent()!.status]}` : t().term.ended}
          right={
            <View class="flex-row items-center">
              <If when={!remote}>
                <IconBtn icon="image-plus" label={t().term.sendPhoto} testID="term-send-photo" color="muted-foreground" onPress={() => void sendPhotos(props.id)} />
              </If>
              <View class="mr-2 flex-row rounded-full bg-muted p-0.5">
                <Seg label={t().term.smart} on={!raw()} onPress={() => raw.set(false)} testID="mode-smart" />
                <Seg label={t().term.raw} on={raw()} onPress={() => raw.set(true)} testID="mode-raw" />
              </View>
            </View>
          }
        />
        <Terminal
          testID="terminal"
          class="flex-1"
          conn={conn}
          smart={!raw()}
          active={onTop()}
          busy={agent()?.status === "working"}
          handle={(h) => (term = h)}
          onCompose={() => composeOpen.set(true)}
          onOpenPath={(path, _line, rect) => {
            if (remote) void openRemotePath(agentById(props.id)?.tab ?? "", path, rect);
            else if (isImagePath(path)) {
              if (!openImagePath(props.id, path, rect)) toast(t().term.notFoundOnComputer(path.split("/").pop() ?? path), { icon: "triangle-alert" });
            } else nav.push({ name: "diff", id: props.id, path });
          }}
          onStress={(fps) => session?.stress(fps)}
          onInfo={(i) => console.log(`[term ${props.id}] ${i.renderer} ${i.cols}×${i.rows}`)}
          onLog={(msg) => console.log(`[term ${props.id}] page: ${msg}`)}
        />
        {/* 精简模式:终端里的选择菜单变成原生面板。回答后先显示约 2 秒「已允许 · 撤回」,到时才往终端里按那个数字 */}
        <If when={!raw() && pendingAnswer()?.id !== props.id ? panelAsk() : undefined}>
          {(ask) => (
            <ChoicePanel
              ask={ask()}
              onChoose={(id, label, i) => {
                if (remote) {
                  // 真连:2 秒撤回期后 POST /api/answer 按那个选项的键
                  answerWithUndo(props.id, label, verbFor(ask(), id, label, i), undefined, ask().options.find((o) => o.id === id)?.key);
                  return;
                }
                // 终端菜单的顺序是 Claude Code 的:1 允许、2 以后这类都允许、3 拒绝
                const key = ask().kind === "question" ? i + 1 : id === "allow" ? 1 : id === "always" ? 2 : 3;
                answerWithUndo(props.id, label, verbFor(ask(), id, label, i), () => session?.send(String(key)));
              }}
            />
          )}
        </If>
        <If when={rterm && connState() === "online" && rterm.state() !== "online" && rterm.state() !== "exited"}>
          <View class="absolute inset-x-0 top-0 items-center" style={{ pointerEvents: "none" }}>
            <View testID="term-reconnecting" class="mx-4 mt-14 max-w-[340px] flex-row items-center gap-1.5 rounded-2xl bg-muted px-3 py-1 shadow-sm">
              <View class="size-1.5 rounded-full bg-ai" />
              <Text maxFontSizeMultiplier={1.2} class="line-clamp-2 shrink text-xs leading-4 text-muted-foreground">{t().term.reconnecting}</Text>
            </View>
          </View>
        </If>
        <If when={!raw() && pendingAnswer()?.id === props.id ? pendingAnswer() : undefined}>
          {(p) => (
            <View class="rounded-t-3xl border-t border-border bg-card px-4 pb-[calc(env(safe-area-inset-bottom)+12px)] pt-3">
              <UndoBar verb={p().verb} onUndo={undoPending} />
            </View>
          )}
        </If>
        {/* 撤回期过了:浮一个「正在送… / 已送到」(不占位置,终端不用跟着改尺寸) */}
        <If when={!raw() && !pendingAnswer() && deliveryState()?.id === props.id}>
          <View class="absolute inset-x-0 bottom-0 items-center pb-[calc(env(safe-area-inset-bottom)+72px)]" style={{ pointerEvents: "none" }}>
            <Each of={deliveryState() ? [deliveryState()!] : []} key={(x) => x.n}>
              {(x) => <DeliveryBar d={x()} />}
            </Each>
          </View>
        </If>
      </View>
      <ComposeSheet
        open={composeOpen()}
        who={agent()?.worktree ?? ""}
        onClose={() => composeOpen.set(false)}
        onSend={(text) => {
          composeOpen.set(false);
          term?.paste(text, true);
        }}
      />
    </NavPage>
  );
}

function Seg(props: { label: string; on: boolean; onPress: () => void; testID?: string }) {
  return (
    <Button
      testID={props.testID}
      onPress={props.onPress}
      selected={props.on}
      class="h-8 items-center justify-center rounded-full px-3 transition-colors duration-150 selected:bg-card"
    >
      <Text maxFontSizeMultiplier={1.3} class={`text-sm ${props.on ? "font-semibold text-foreground" : "text-muted-foreground"}`}>{props.label}</Text>
    </Button>
  );
}

/** 「写一段」:原生多行输入。草稿关掉也留着,下次接着写。 */
const drafts = new Map<string, string>();
function ComposeSheet(props: { open: boolean; who: string; onClose: () => void; onSend: (text: string) => void }) {
  trackOverlay(() => props.open, props.onClose);
  return (
    <Sheet
      open={props.open}
      onOpenChange={(e) => (e.open ? undefined : props.onClose())}
      closeOnSwipe
      popupClass="rounded-t-3xl bg-card px-4 pt-3 pb-[calc(env(safe-area-inset-bottom)+12px)]"
      backdropClass="bg-scrim"
    >
      <ComposeBody who={props.who} onSend={props.onSend} onClose={props.onClose} />
    </Sheet>
  );
}
function ComposeBody(props: { who: string; onSend: (text: string) => void; onClose: () => void }) {
  const text = signal(drafts.get(props.who) ?? "");
  const height = signal(96);
  let input: InputRef | undefined;
  setTimeout(() => input?.focus(), 60);
  const send = () => {
    const body = text().replace(/\s+$/, "");
    if (!body) return;
    drafts.delete(props.who);
    props.onSend(body);
  };
  return (
    // 键盘弹出时整块抬到键盘上面
    <View class="gap-3 pb-[env(keyboard-inset-height)]">
      <View class="h-1 w-10 self-center rounded-full bg-border" />
      <View class="flex-row items-center justify-between">
        <Text class="text-base font-semibold text-foreground">{t().term.writeTo(props.who)}</Text>
        <Text class="text-xs text-muted-foreground">{t().term.composeHint}</Text>
      </View>
      <Input
        ref={(r) => (input = r)}
        testID="compose-input"
        multiline
        value={text()}
        onChange={({ value }) => {
          text.set(value);
          drafts.set(props.who, value);
        }}
        onContentSizeChange={({ size }) => height.set(Math.min(220, Math.max(96, size.height + 24)))}
        placeholder={t().term.composePlaceholder}
        class="rounded-(--radius-control) border border-border bg-background px-3 py-2.5 text-base text-foreground"
        style={{ height: height() }}
      />
      <View class="flex-row gap-2">
        <Btn grow label={t().term.collapse} onPress={props.onClose} testID="compose-cancel" />
        <Btn grow tone="primary" icon="send" label={t().term.send} disabled={!text().trim()} onPress={send} testID="compose-send" />
      </View>
    </View>
  );
}

/** 授权 / 提问面板。按钮排法和「等你」卡片一样(同一个 AnswerButtons):「允许」占满一行放最下面,另外的在它上面一行;
 *  有风险的标琥珀、写后果、没有「以后这类都允许」、按住才允许;刚出现 0.5 秒内不响应。
 *  键盘弹出时收成一行(终端留出地方),点一下再展开。 */
function ChoicePanel(props: { ask: NonNullable<Agent["ask"]>; onChoose: (id: string, label: string, i: number) => void }) {
  const m = createMotion({ enter: "slideInUp", duration: 300 });
  const expanded = signal(false);
  const kbd = () => keyboardFrame().height > 0;
  // 横屏(矮)时面板展开会把终端整个盖住,和键盘弹出时一样先收成一行
  const short = () => windowSize().height < 520;
  const compact = () => (kbd() || short()) && !expanded();
  const high = props.ask.kind === "permission" && props.ask.risk === "high";
  const arming = createArming(() => !compact());
  let chosen = false;
  const title = () => (props.ask.kind === "permission" ? t().term.itWants(props.ask.title) : props.ask.detail ?? props.ask.title);
  return (
    <View
      testID="choice-panel"
      class={`gap-3 overflow-hidden rounded-t-3xl border-t bg-card px-4 pt-4 shadow-lg ${kbd() ? "pb-3" : "pb-[calc(env(safe-area-inset-bottom)+12px)]"} ${high ? "border-warn" : "border-border"}`}
      style={m.style}
    >
      <If
        when={!compact()}
        else={
          <Button testID="choice-expand" onPress={() => expanded.set(true)} class="flex-row items-center gap-2 active:opacity-60">
            <View class={`size-2 rounded-full ${high ? "bg-warn" : "bg-danger"}`} />
            <Text class="truncate flex-1 text-sm font-semibold text-foreground">{title()}</Text>
            <Text class="text-sm text-muted-foreground">{t().term.expand}</Text>
            <Icon name="chevron-down" size={16} color="muted-foreground" />
          </Button>
        }
      >
        <View class="flex-row items-center gap-2">
          <View class="size-2 rounded-full bg-danger" />
          <Text class="flex-1 text-sm font-semibold text-foreground">{title()}</Text>
          <If when={high}>
            <View class="flex-row items-center gap-1">
              <Icon name="triangle-alert" size={14} color="warn" />
              <Text class="text-xs font-semibold text-warn">{t().term.risky}</Text>
            </View>
          </If>
          <If when={kbd() || short()}>
            <Button onPress={() => expanded.set(false)} class="px-1 active:opacity-60">
              <Text class="text-sm text-muted-foreground">{t().term.collapse}</Text>
            </Button>
          </If>
        </View>
        <If when={props.ask.kind === "permission"}>
          <View class="rounded-(--radius-control) bg-term px-3 py-2.5">
            <Text class="font-mono text-sm text-term-fg">{props.ask.detail}</Text>
          </View>
        </If>
        <If when={high && props.ask.consequence}>
          <Text testID="panel-consequence" class="text-sm leading-5 text-foreground">{props.ask.consequence}</Text>
        </If>
        <View style={{ opacity: arming.opacity }}>
          <AnswerButtons
            ask={props.ask}
            armed={arming.armed()}
            idPrefix="panel-"
            onChoose={(id, label, i) => {
              if (chosen) return;
              chosen = true;
              props.onChoose(id, label, i);
            }}
          />
        </View>
      </If>
    </View>
  );
}
