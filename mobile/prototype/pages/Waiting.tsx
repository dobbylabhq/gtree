// 「等你」:每个在等你的 agent 一张卡。点按钮才算回答;滑走只是「先放一放」。
// 防误操作(docs/mobile.md 第 16、17 条):有风险的卡标琥珀、按住才允许;新卡 0.5 秒内按钮不响应;
// 回答后先显示约 2 秒「已允许 · 撤回」才真正发出。
import { cleanup, createAnimatedValue, createMotion, effect, fontScale, Scroll, signal, Text, View, windowSize } from "nsh";
import { Button } from "nsh/base";
import type { Agent, DelegateInfo } from "../data";
import { nav } from "../nav";
import { allAgents, answerWithUndo, deliveryState, handledCount, hasSwiped, later, pendingAnswer, undoPending, waitingQueue, agentById } from "../store";
import { askMinutes, isDelegateId } from "../remote/map";
import { agentsLoaded, cachedAt, computerName, connState, hasView, isRemote, nowSec } from "../source";
import { setTab } from "../tabs";
import { AnswerButtons, createArming, DeliveryBar, isHighRisk, LastSaid, UndoBar, verbFor } from "../ui/answer";
import { Btn, Icon, LineCounts, PageHeader, PathText, StatusDot } from "../ui/kit";
import { Thumb } from "../ui/image-viewer";
import { imagesOf, openAgentImages, sendPhotos } from "./pictures";
import { t } from "../i18n";
import { canStartTask } from "./NewTask";
import { openAgent, pageFor } from "./open";
import { runningInApp } from "../remote/boot";
import { preloadTerminal } from "./lazy";

/** 用着缓存(mobile.md 1c)时页头那句:「3 小时前的样子 · 正在接上 MacBook…」;20 秒还没接上换成「没接上 MacBook · 显示的是…」。 */
function staleLine(slow: boolean) {
  const ago = t().home.ago(Math.max(0, nowSec() - Math.floor(cachedAt() / 1000)));
  return slow ? t().home.staleOffline(ago, computerName()) : t().home.staleConnecting(ago, computerName());
}

/** 「都处理完了」下面最多列几个在干活的(多的写「还有 N 个」、点了去「全部」)。 */
const WORKING_MAX = 3;

export function WaitingTab(props: { onNewTask: () => void }) {
  // 前两张都渲染好(第二张垫在下面):第一张飞走时,下面那张已经画好,不会露出一下空白
  const top = () => waitingQueue().slice(0, 2).reverse();
  const count = () => waitingQueue().length;
  // 委派卡片不是「停下来的 agent」,分开数
  const waitingSummary = () => {
    const d = waitingQueue().filter((a) => isDelegateId(a.id)).length;
    const n = count() - d;
    // 要短:小屏上页头右边还有按钮,原来「5 个 agent 停下来等你 · 1 个委派等你批准 · 已连到 …」被截成「已…」
    return t().home.waitingSummary(n, d);
  };
  // 用着缓存超过 20 秒还没接上:页头改说「没接上」
  const slow = signal(false);
  effect(() => {
    if (!cachedAt()) return slow.set(false);
    const timer = setTimeout(() => slow.set(true), 20_000);
    cleanup(() => clearTimeout(timer));
  });
  /** 还什么都没有可画(第一次连、没有缓存) */
  const blank = () => isRemote() && !hasView();
  /** 卡片区还要留着:有卡、撤回期、或者刚发出去在等「已送到」 */
  const cards = () => count() > 0 || !!pendingAnswer() || !!deliveryState();
  return (
    <View class="flex-1 bg-background">
      <PageHeader
        large
        title={t().home.tabWaiting}
        subtitle={
          isRemote() && cachedAt()
            ? staleLine(slow())
            : isRemote() && !agentsLoaded()
            ? t().home.connectingTo(computerName())
            : isRemote() && connState() !== "online"
              ? // 断线时别还写「已连到」:这时看到的是断线前的样子
                t().home.reconnectingTo(computerName())
              : count()
                ? waitingSummary()
                : t().home.connectedTo(computerName())
        }
        right={
          // 新开任务:这里只放一个无底色的 ＋(卡片才是主角),带字的胶囊在「全部」页头
          <If when={canStartTask()}>
            <Button onPress={props.onNewTask} accessibilityLabel={t().task.plusLabel} testID="new-task-plus" class="mr-1 size-11 items-center justify-center rounded-full active:bg-muted">
              <Icon name="plus" size={22} color="muted-foreground" />
            </Button>
          </If>
        }
      />
      <If when={blank()}>
        <View testID="loading" class="flex-1 items-center justify-center">
          <Text class="text-sm text-muted-foreground">{t().home.loading}</Text>
        </View>
      </If>
      <If
        when={!blank() && cards()}
        else={
          <If when={!blank()}>
            {/* 用着缓存、里面没有在等的:先不说「都处理完了」(那是一句承诺,电脑上可能刚有新的),只列在干活的 */}
            <If when={isRemote() && cachedAt()} else={<AllClear onNewTask={props.onNewTask} />}>
              <StaleIdle />
            </If>
          </If>
        }
      >
        <View class="flex-1 px-4 pt-4">
          <View class="relative flex-1">
            <If when={count() === 0}>
              <View class="flex-1 items-center justify-center">
                <Text class="text-sm text-muted-foreground">{t().home.lastOne}</Text>
              </View>
            </If>
            {/* 后面还有几张:露出两道边,告诉你不止这一个 */}
            <If when={count() > 2}>
              <View class="absolute inset-x-6 bottom-0 top-0 rounded-(--radius-card) border border-border bg-card opacity-50" style={{ translate: [0, 16] }} />
            </If>
            <If when={count() > 1}>
              <View class="absolute inset-x-3 bottom-0 top-0 rounded-(--radius-card) border border-border bg-card opacity-80" style={{ translate: [0, 8] }} />
            </If>
            <Each of={top()} key={(a) => `${a.id}|${a.ask?.sig ?? ""}`}>
              {(a) => <AskCard agent={a()} front={waitingQueue()[0]?.id === a().id} total={count()} />}
            </Each>
          </View>
          <View class={`flex-row items-center justify-center px-2 ${windowSize().height < 520 ? "min-h-10 pb-1 pt-3" : "min-h-14 pb-2 pt-4"}`}>
            <If
              when={pendingAnswer()}
              else={
                <If
                  when={deliveryState()}
                  else={
                    <If when={!hasSwiped() && count() > 1}>
                      <Text maxFontSizeMultiplier={1.3} class="text-center text-xs text-muted-foreground">{t().home.swipeHint}</Text>
                    </If>
                  }
                >
                  {/* 撤回期过了:同一个位置换成「正在送… / 已送到 · 名字」 */}
                  {/* 函数子节点放在 else 里编译器不展开(实测:整段不出来),直接读 deliveryState() */}
                  <Each of={deliveryState() ? [deliveryState()!] : []} key={(x) => x.n}>
                    {(x) => <DeliveryBar d={x()} />}
                  </Each>
                </If>
              }
            >
              {(p) => <UndoSlot who={agentById(p().id)?.worktree ?? ""} verb={p().verb} />}
            </If>
          </View>
        </View>
      </If>
    </View>
  );
}

function UndoSlot(props: { who: string; verb: string }) {
  const m = createMotion({ enter: "fadeInUp", duration: 220 });
  return (
    <View class="flex-1" style={m.style}>
      <UndoBar who={props.who} verb={props.verb} onUndo={undoPending} />
    </View>
  );
}

function AskCard(props: { agent: Agent; front: boolean; total: number }) {
  const a = props.agent; // 卡片按 id 建,换一张就是新组件
  const ask = a.ask!;
  // 只能去终端里答的(没有按钮):终端页的代码先在后台取着(网页版按需下载)
  if (ask.options.length === 0 && ask.kind !== "delegate") void preloadTerminal().catch(() => {});
  const x = createAnimatedValue(0);
  const m = createMotion({ enter: "fadeInUp", duration: 320 });
  const leaving = signal(false);
  const high = isHighRisk(ask);
  // 0.5 秒内按钮不响应:到了最前面才开始算
  const arming = createArming(() => props.front && !leaving());
  // 被「先放一放」挪到后面的那张会垫回下面:复位
  effect(() => {
    if (!props.front) {
      x.set(0);
      leaving.set(false);
    }
  });
  const files = () => a.changes.filter((f) => !f.image);
  const waited = () => askMinutes(ask, nowSec());
  const big = () => fontScale() > 1.3;
  // 横屏(矮):回答区固定在底部会把内容挤没,只剩按钮 —— 看不到命令就批了。改成左右排:内容在左边滚,按钮在右边
  const side = () => windowSize().height < 520 && windowSize().width > windowSize().height;
  const answers = () => (
    <View style={{ opacity: arming.opacity }}>
      <If
        when={ask.options.length > 0 && (!isRemote() || a.tab || ask.kind === "delegate")}
        else={
          <If
            when={!isRemote() || a.tab}
            else={<Text testID="external-note" class="py-2 text-center text-sm leading-5 text-muted-foreground">{t().home.externalNote}</Text>}
          >
            <Btn testID="open-term-answer" label={t().home.answerInTerminal} icon="terminal" onPress={() => nav.push({ name: "terminal", id: a.id })} />
          </If>
        }
      >
        <AnswerButtons ask={ask} armed={arming.armed()} stack={big()} onChoose={(id, label, i) => choose(id, label, i)} />
      </If>
    </View>
  );

  const choose = async (id: string, label: string, i: number) => {
    if (leaving() || !arming.armed()) return;
    leaving.set(true);
    await m.play({ duration: 240, keyframes: { opacity: [1, 0], translateY: [0, -36], scale: [1, 0.96] } });
    answerWithUndo(a.id, label, verbFor(ask, id, label, i), undefined, ask.options.find((o) => o.id === id)?.key);
  };

  const skip = async (dir: number, velocity = 0) => {
    if (leaving()) return;
    if (waitingQueue().length < 2) {
      // 只剩这一张:滑不走,弹回来
      void x.spring(0, { velocity });
      return;
    }
    leaving.set(true);
    await x.timing(dir * 520, { duration: 200, easing: "easeIn" });
    later(a.id);
  };

  return (
    <View
      testID={`card-${a.id}`}
      pan={{ x }}
      onPanEnd={(e) => {
        const projected = (e.value?.x ?? 0) + e.velocity.x * 0.2;
        if (Math.abs(projected) > 120) void skip(Math.sign(projected), e.velocity.x);
        else void x.spring(0, { velocity: e.velocity.x });
      }}
      class={`absolute inset-0 overflow-hidden rounded-(--radius-card) border bg-card shadow-lg transition-transform duration-200 ${side() ? "flex-row" : ""} ${high ? "border-warn/50" : "border-border"}`}
      style={{
        pointerEvents: props.front ? "auto" : "none",
        scale: props.front ? 1 : 0.97,
        translate: [x, 0],
        rotate: x.interpolate({ inputRange: [-400, 0, 400], outputRange: [-7, 0, 7] }),
        ...m.style,
      }}
    >
      {/* 有风险:左边一道琥珀条(不整卡涂满) */}
      <If when={high}>
        <View testID="risk-bar" class="absolute inset-y-0 left-0 w-1.5 bg-warn" style={{ pointerEvents: "none", zIndex: 2 }} />
      </If>
      <Scroll class="flex-1" contentClass="gap-4 p-5">
        {/* 大字号:名字一行、等了多久换到下一行,项目名不被截成「g…」 */}
        <View class={big() ? "gap-1" : "flex-row items-center gap-2"}>
          <View class={`flex-row items-center gap-2 ${big() ? "" : "flex-1"}`}>
            <StatusDot status="waiting" size="md" />
            <If
              when={ask.delegate}
              else={
                <Text class={`${big() ? "flex-1" : "truncate flex-1"} text-sm text-muted-foreground`}>
                  <Text class="font-semibold text-foreground">{a.worktree}</Text>  {a.project}
                </Text>
              }
            >
              {(d) => (
                <Text testID="delegate-from" class={`${big() ? "flex-1" : "truncate flex-1"} text-sm text-muted-foreground`}>
                  <Text class="font-semibold text-foreground">{t().home.delegate}</Text>  {t().home.delegateFrom(d().from || t().home.someAgent)}
                </Text>
              )}
            </If>
          </View>
          {/* 等得不久就是灰字;超过 10 分钟才变红。用着缓存时不写(按现在的时间算会写成「等了 180 分钟」还标红) */}
          <If when={!(isRemote() && cachedAt())}>
            <Text class={`text-xs ${big() ? "pl-[18px]" : ""} ${waited() > 10 ? "font-medium text-danger" : "text-muted-foreground"}`}>{waited() < 1 && isRemote() ? t().home.justStopped : t().home.waitedMin(waited())}</Text>
          </If>
        </View>

        <View class="gap-2.5">
          <View class="flex-row items-center gap-2">
            <Text class={`text-xl font-bold text-foreground ${ask.delegate ? "flex-1" : ""}`}>{ask.title}</Text>
            <If when={high}>
              <View class="flex-row items-center gap-1">
                <Icon name="triangle-alert" size={16} color="warn" />
                <Text class="text-sm font-semibold text-warn">{t().home.risky}</Text>
              </View>
            </If>
          </View>
          <If
            when={ask.kind === "permission"}
            else={
              <If when={ask.delegate} else={<Text class="text-lg leading-7 text-foreground">{ask.detail}</Text>}>
                {(d) => <DelegateBody info={d()} body={ask.detail ?? ""} />}
              </If>
            }
          >
            <View class="rounded-(--radius-control) bg-term px-3.5 py-3">
              {/* 命令太长、开头滚出了电脑屏幕:明说,别让人以为这就是整条命令 */}
              <If when={ask.truncated}>
                <Text testID="detail-truncated" class="pb-1 text-xs text-warn">{t().home.truncated}</Text>
              </If>
              <Text testID="ask-detail" class="font-mono text-sm leading-5 text-term-fg">{ask.detail}</Text>
            </View>
          </If>
          <If when={high && ask.consequence}>
            <ConsequenceLine text={ask.consequence ?? ""} />
          </If>
        </View>

        <If when={a.relation?.kind === "conflict"}>
          <Button
            onPress={() => nav.push({ name: "conflict", id: a.relation!.conflictId! })}
            class="flex-row items-center gap-2 rounded-(--radius-control) border border-warn/40 px-3 py-2.5 active:bg-muted"
          >
            <Icon name="triangle-alert" size={16} color="warn" />
            <Text class="flex-1 text-sm text-warn">{a.relation!.text}</Text>
            <Icon name="chevron-right" size={16} color="warn" />
          </Button>
        </If>

        <If when={imagesOf(a).length > 0}>
          <View class="gap-1.5">
            <Text class="text-xs font-semibold text-muted-foreground">{t().home.imagesChanged(imagesOf(a).length)}</Text>
            <Scroll horizontal scrollbar={false} contentClass="flex-row gap-2">
              <Each of={imagesOf(a)} key={(img) => img.key}>
                {(img, i) => <Thumb image={img()} size={72} testID={`card-thumb-${i()}`} onPress={() => openAgentImages(a.id, i())} />}
              </Each>
            </Scroll>
          </View>
        </If>

        <If when={files().length > 0}>
          <View class="gap-1">
            <View class="flex-row items-center justify-between">
              <Text class="text-xs font-semibold text-muted-foreground">{t().home.filesChanged(a.changes.length)}</Text>
              <Button testID="all-changes" onPress={() => nav.push({ name: "changes", id: a.id })} class="-my-3 min-h-11 flex-row items-center gap-0.5 px-1 active:opacity-60">
                <Text class="text-xs text-muted-foreground">{t().home.allChanges}</Text>
                <Icon name="chevron-right" size={12} color="muted-foreground" />
              </Button>
            </View>
            <View class="overflow-hidden rounded-(--radius-control) border border-border">
              <Each of={files().slice(0, 3)} key={(f) => f.path}>
                {(f, i) => (
                  <Button
                    onPress={() => nav.push({ name: "diff", id: a.id, path: f().path })}
                    class={`flex-row items-center gap-3 px-3 py-2.5 active:bg-muted ${i() > 0 ? "border-t border-border" : ""}`}
                  >
                    <View class="flex-1">
                      <PathText path={f().path} />
                    </View>
                    <LineCounts added={f().added} removed={f().removed} />
                  </Button>
                )}
              </Each>
            </View>
          </View>
        </If>

        <View class="-my-2 flex-row flex-wrap gap-x-4">
          <If when={(!isRemote() || a.tab) && !ask.delegate}>
            {/* Claude Code 先进对话页(对话页右上角有终端);别的 agent 进终端 */}
            <Button
              testID="card-open-terminal"
              onPress={() => openAgent(a)}
              class="min-h-11 flex-row items-center gap-2 rounded-full px-1 active:opacity-60"
            >
              <Icon name={pageFor(a) === "chat" ? "message-square-text" : "terminal"} size={16} color="muted-foreground" />
              <Text class="text-sm text-muted-foreground">{pageFor(a) === "chat" ? t().home.openChat : t().home.openTerminal}</Text>
              <Icon name="chevron-right" size={14} color="muted-foreground" />
            </Button>
          </If>
          <If when={!isRemote() && !ask.delegate}>
            <Button
              testID="card-send-photo"
              onPress={() => void sendPhotos(a.id)}
              class="min-h-11 flex-row items-center gap-2 rounded-full px-1 active:opacity-60"
            >
              <Icon name="image-plus" size={16} color="muted-foreground" />
              <Text class="text-sm text-muted-foreground">{t().home.sendPhoto}</Text>
            </Button>
          </If>
        </View>
        {/* 命令卡下面原本空着:放它最后说的几句,让人知道为什么要做 */}
        <LastSaid said={ask.said ?? (ask.reason ? [ask.reason] : undefined)} />
      </Scroll>

      {/* 回答区固定在卡片底部(拇指区),任何字号下都够得着;内容在上面滚。
          大字号时按钮文字放大有上限(Btn 里 1.3 倍),两个按钮竖着排 */}
      <View class={`gap-2 border-border bg-card ${side() ? "w-[42%] justify-end border-l p-3" : `border-t ${big() ? "p-3" : "p-4"}`}`}>{answers()}</View>
    </View>
  );
}

/** 委派卡片的正文:交给对方的原话(纯确认就是要确认的事)。批准由电脑上的 gtree 去做,层数 / 并发上限照查。 */
function DelegateBody(props: { info: DelegateInfo; body: string }) {
  const label = () =>
    props.info.kind === "open" ? t().home.delegateTask : props.info.kind === "send" ? t().home.delegateSend : props.info.kind === "interrupt" ? "" : t().home.delegateConfirm;
  return (
    <View class="gap-1.5">
      <If when={label() && props.body}>
        <Text class="text-xs font-semibold text-muted-foreground">{label()}</Text>
      </If>
      <If when={props.body}>
        <View class="rounded-(--radius-control) bg-muted px-3.5 py-3">
          <Text testID="delegate-body" class="text-[15px] leading-6 text-foreground">{props.body}</Text>
        </View>
      </If>
      <If when={props.info.kind === "interrupt"}>
        <Text class="text-[15px] leading-6 text-foreground">{t().home.delegateInterrupt}</Text>
      </If>
      <Text class="text-xs leading-5 text-muted-foreground">{t().home.delegateNote}</Text>
    </View>
  );
}

/** 有风险时,命令下面一句人话写后果。 */
function ConsequenceLine(props: { text: string }) {
  return (
    <Text testID="consequence" class="text-[15px] leading-6 text-foreground">
      {props.text}
    </Text>
  );
}

function AllClear(props: { onNewTask: () => void }) {
  const m = createMotion({ enter: "zoomIn", duration: 380 });
  const working = () => allAgents().filter((a) => a.status === "working");
  const body = () => (runningInApp() ? t().home.allClearBodyApp : t().home.allClearBody) + (handledCount() ? t().home.handledToday(handledCount()) : "");
  const buttons = () => (
    <View class="flex-row gap-2">
      <Btn label={t().home.seeAll} onPress={() => setTab(1)} />
      {/* 都处理完了:最可能的下一步就是派活,只有这一处用实心主色 */}
      <If when={canStartTask()}>
        <Btn testID="new-task-empty" tone="primary" icon="plus" label={t().task.btn} onPress={props.onNewTask} />
      </If>
    </View>
  );
  return (
    <If
      when={working().length > 0}
      else={
        // 没有在干活的:还是居中的样子
        <View testID="all-clear" class="flex-1 items-center justify-center gap-3 px-10" style={m.style}>
          <View class="mb-2 size-20 items-center justify-center rounded-full bg-muted">
            <Icon name="check" size={36} stroke={2.4} color="muted-foreground" />
          </View>
          <Text class="text-xl font-bold text-foreground">{t().home.allClear}</Text>
          <Text class="text-center text-sm leading-5 text-muted-foreground">{body()}</Text>
          <View class="mt-4">{buttons()}</View>
        </View>
      }
    >
      {/* 有在干活的:上面一段紧凑的「都处理完了」+ 按钮(放列表上面,位置不随列表长短飘),下面列出在干活的 */}
      <Scroll testID="all-clear" class="flex-1" contentClass="gap-6 px-4 pb-8 pt-6">
        <View class="items-center gap-2 px-6" style={m.style}>
          <View class="mb-1 size-12 items-center justify-center rounded-full bg-muted">
            <Icon name="check" size={24} stroke={2.4} color="muted-foreground" />
          </View>
          <Text class="text-lg font-bold text-foreground">{t().home.allClear}</Text>
          <Text class="text-center text-sm leading-5 text-muted-foreground">{body()}</Text>
          <View class="mt-2">{buttons()}</View>
        </View>
        <WorkingList />
      </Scroll>
    </If>
  );
}

/** 用着缓存、里面没有在等的:只列在干活的(没有就照旧写「正在接上电脑…」)。 */
function StaleIdle() {
  return (
    <If
      when={allAgents().some((a) => a.status === "working")}
      else={
        <View testID="loading" class="flex-1 items-center justify-center">
          <Text class="text-sm text-muted-foreground">{t().home.loading}</Text>
        </View>
      }
    >
      <Scroll testID="stale-idle" class="flex-1" contentClass="px-4 pb-8 pt-4">
        <WorkingList />
      </Scroll>
    </If>
  );
}

/** 「在干活 · N」:最多 WORKING_MAX 行(深青的点 + 名字 + 在干什么,点进对话页),多的写「还有 N 个在干活 ›」、点了去「全部」。 */
function WorkingList() {
  const working = () => allAgents().filter((a) => a.status === "working");
  const shown = () => working().slice(0, WORKING_MAX);
  const more = () => working().length - shown().length;
  return (
    <View class="gap-2">
      <Text class="px-1 text-xs font-semibold text-muted-foreground">{t().home.workingTitle(working().length)}</Text>
      <View class="overflow-hidden rounded-(--radius) border border-border bg-card">
        <Each of={shown()} key={(a) => a.id}>
          {(a, i) => (
            <Button
              testID={`working-row-${a().id}`}
              onPress={() => openAgent(a())}
              class={`flex-row items-center gap-3 px-4 py-3 active:bg-muted ${i() > 0 ? "border-t border-border" : ""}`}
            >
              <StatusDot status="working" size="md" />
              <View class="flex-1 gap-0.5">
                <Text class="truncate text-base font-semibold text-foreground">{a().worktree}</Text>
                <Text class="truncate text-sm text-ai">{oneLine(a().doing) || t().home.statusWorking}</Text>
              </View>
              <Icon name="chevron-right" size={18} color="muted-foreground" />
            </Button>
          )}
        </Each>
        <If when={more() > 0}>
          <Button testID="more-working" onPress={() => setTab(1)} class="flex-row items-center justify-between border-t border-border px-4 py-3 active:bg-muted">
            <Text class="text-sm text-muted-foreground">{t().home.moreWorking(more())}</Text>
            <Icon name="chevron-right" size={16} color="muted-foreground" />
          </Button>
        </If>
      </View>
    </View>
  );
}

/** 「在干什么」常带换行(粘贴进去的一段话):压成一行再截。 */
const oneLine = (s: string) => s.replace(/\s+/g, " ").trim();
