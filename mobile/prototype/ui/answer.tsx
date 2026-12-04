// 回答一个授权 / 提问:「等你」卡片和终端里的面板共用这一份(第 18 条:同一种授权在哪都同一排法)。
// - 按风险分级(第 16 条):high 的没有「以后这类都允许」,「允许」要按住约 0.8 秒,按钮上有进度填充,松早了不算;
//   low 的「以后这类都允许」放行范围用一行小字写在这排按钮下面(按钮外,按钮里只放名字)。
// - 防连点(第 17 条):刚出现的 0.5 秒里按钮不响应、看着也稍淡;回答后先显示约 2 秒「已允许 · 撤回」才真正发出(store)。
import { cleanup, createAnimatedValue, createMotion, effect, signal, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { Ask } from "../data";
import { t } from "../i18n";
import { Btn, Icon } from "./kit";
import { linkOk } from "../source";
import { type Delivery, SENDING_SHOW_MS } from "../store";
import { toast } from "./toast";

/** 按钮还灰着时点了:真连还没接上(回到前台正在探活、先画着缓存)就说一声,别让人以为没点上(第 6 条)。
 *  刚出现的 0.5 秒防连点不提示。 */
function blocked() {
  if (!linkOk()) toast(t().home.notYetConnected, { icon: "clock" });
}

/** 新卡出现后按钮多久才响应。 */
export const ARM_MS = 500;
/** 「按住允许」要按多久。 */
export const HOLD_MS = 800;

export const isHighRisk = (ask: Ask) => (ask.kind === "permission" || ask.kind === "delegate") && ask.risk === "high";

/** 回答后撤回条上的字。 */
export function verbFor(ask: Ask, optionId: string, label: string, index: number): string {
  const c = t().chat;
  if (ask.kind === "question") return c.pickedN(index + 1);
  if (ask.kind === "delegate") return optionId === "allow" ? c.approved : c.denied;
  if (optionId === "allow") return c.allowed;
  if (optionId === "always") return c.allowedAlways;
  if (optionId === "deny") return c.denied;
  return c.picked(label);
}

/** 「在等你」的按钮在 `active` 变真之后 ARM_MS 才响应;返回「现在能不能点」和绑在按钮区上的透明度。 */
export function createArming(active: () => boolean) {
  const armed = signal(false);
  const opacity = createAnimatedValue(0.45);
  let timer: ReturnType<typeof setTimeout> | undefined;
  effect(() => {
    if (timer) clearTimeout(timer);
    // 真连时还没确认通着(回到前台正在探活、断线重连中)也置灰:点了也送不到,还可能是在回答一张已经过期的卡
    if (active() && linkOk()) {
      armed.set(false);
      opacity.set(0.45);
      void opacity.timing(1, { duration: ARM_MS, easing: "easeOut" });
      timer = setTimeout(() => armed.set(true), ARM_MS);
    } else {
      armed.set(false);
      opacity.set(0.45);
    }
  });
  return { armed: () => armed(), opacity };
}

/** 一组回答按钮。`onChoose(选项 id, 文字, 第几个)`。 */
export function AnswerButtons(props: {
  ask: Ask;
  armed: boolean;
  onChoose: (id: string, label: string, index: number) => void;
  /** 大字号:两个按钮竖着排。 */
  stack?: boolean;
  /** testID 前缀(卡片 "",面板 "panel-")。 */
  idPrefix?: string;
}) {
  const pre = () => props.idPrefix ?? "";
  const opt = (id: string) => props.ask.options.find((o) => o.id === id);
  const idx = (id: string) => props.ask.options.findIndex((o) => o.id === id);
  const pick = (id: string) => {
    if (!props.armed) return blocked();
    const o = opt(id);
    if (o) props.onChoose(id, o.label, idx(id));
  };
  return (
    <If
      // 授权和委派都是「拒绝 / 允许」这一排;提问是编号选项
      when={props.ask.kind !== "question"}
      else={
        <View class="gap-2">
          <Each of={props.ask.options} key={(o) => o.id}>
            {(o, i) => (
              <Btn
                testID={`${pre()}opt-${o().id}`}
                label={`${i() + 1}. ${o().label}`}
                hint={o().hint}
                onPress={() => (props.armed ? props.onChoose(o().id, o().label, i()) : blocked())}
              />
            )}
          </Each>
        </View>
      }
    >
      <View class="gap-2">
        <If
          when={isHighRisk(props.ask)}
          else={
            <View class="gap-1.5">
              <View class={props.stack ? "gap-2" : "flex-row gap-2"}>
                <Btn testID={`${pre()}deny`} grow={!props.stack} label={opt("deny")?.label ?? t().chat.deny} hint={opt("deny")?.hint} onPress={() => pick("deny")} />
                <If when={opt("always")}>
                  {(o) => <Btn testID={`${pre()}always`} grow={!props.stack} label={o().label} onPress={() => pick("always")} />}
                </If>
              </View>
              {/* 放行范围写在按钮外面一行、右对齐贴着「以后这类都允许」(走查 #14:放进半宽按钮里折成 3 行,按钮比「拒绝」高一截)。
                  范围是要用户看清的,不截断:真连时 Claude Code 的原文太长才会折行 */}
              <If when={opt("always")?.hint}>
                {(h) => (
                  <Text testID={`${pre()}always-scope`} maxFontSizeMultiplier={1.3} class="px-1 text-right text-xs leading-4 text-muted-foreground">
                    {t().chat.scope(h())}
                  </Text>
                )}
              </If>
            </View>
          }
        >
          {/* 有风险:没有「以后这类都允许」,只剩拒绝 */}
          <Btn testID={`${pre()}deny`} label={opt("deny")?.label ?? t().chat.deny} hint={opt("deny")?.hint} onPress={() => pick("deny")} />
        </If>
        <If
          when={isHighRisk(props.ask)}
          else={<Btn testID={`${pre()}allow`} tone="primary" size="lg" icon="check" label={opt("allow")?.label ?? t().chat.allow} onPress={() => pick("allow")} />}
        >
          <HoldBtn testID={`${pre()}allow`} label={props.ask.kind === "delegate" ? t().chat.holdApprove : t().chat.holdAllow} disabled={!props.armed} onBlocked={blocked} onDone={() => pick("allow")} />
        </If>
      </View>
    </If>
  );
}

/** 按住才生效的按钮:按下开始填充,填满(HOLD_MS)就算数;中途松手、手指滑走都不算,填充退回去。 */
export function HoldBtn(props: { label: string; onDone: () => void; disabled?: boolean; onBlocked?: () => void; testID?: string }) {
  const p = createAnimatedValue(0);
  const w = signal(320);
  const early = signal(false);
  let holding = false;
  let done = false;
  let downAt = 0;
  let earlyTimer: ReturnType<typeof setTimeout> | undefined;
  const down = async () => {
    if (props.disabled) return props.onBlocked?.();
    if (done) return;
    holding = true;
    downAt = Date.now();
    early.set(false);
    const r = await p.timing(1, { duration: HOLD_MS, easing: "linear" });
    if (r.finished && holding && !done) {
      done = true;
      holding = false;
      props.onDone();
      // 卡片 / 面板马上会走;万一没走(撤回回来是新组件),过一会儿复位
      setTimeout(() => {
        done = false;
        p.set(0);
      }, 600);
    }
  };
  const up = () => {
    if (!holding || done) return;
    holding = false;
    void p.stop().then(() => p.timing(0, { duration: 180, easing: "easeOut" }));
    if (Date.now() - downAt < HOLD_MS) {
      early.set(true);
      if (earlyTimer) clearTimeout(earlyTimer);
      earlyTimer = setTimeout(() => early.set(false), 1800);
    }
  };
  return (
    <Button
      testID={props.testID}
      accessibilityLabel={props.label}
      onPressDown={() => void down()}
      onPressUp={up}
      onLayout={(e) => w.set(e.bounds.size.width)}
      class="min-h-12 flex-row items-center justify-center gap-2 overflow-hidden rounded-(--radius-control) bg-primary px-4 py-3"
    >
      {/* 进度填充:从左往右扫过去 */}
      <View
        class="absolute inset-y-0 left-0 bg-primary-foreground/30"
        style={{ width: w(), translate: [p.interpolate({ inputRange: [0, 1], outputRange: [-w(), 0] }), 0], pointerEvents: "none" }}
      />
      <Icon name="hand" size={18} color="primary-foreground" />
      <View class="items-center">
        <Text maxFontSizeMultiplier={1.3} class="text-base font-semibold text-primary-foreground">{early() ? t().chat.holdLonger : props.label}</Text>
        <Text maxFontSizeMultiplier={1.3} class="text-xs text-primary-foreground opacity-70">{t().chat.holdAbout}</Text>
      </View>
    </Button>
  );
}

/** 「它最后说」:2–3 句,让人知道它为什么要做这件事。 */
export function LastSaid(props: { said?: string[] }) {
  return (
    <If when={props.said?.length ? props.said : undefined}>
      {(said) => (
        <View testID="last-said" class="gap-1.5">
          <Text class="text-xs font-semibold text-muted-foreground">{t().chat.lastSaid}</Text>
          <View class="gap-1 border-l-2 border-border pl-3">
            <Each of={said()}>{(l) => <Text class="text-sm leading-5 text-muted-foreground">{l()}</Text>}</Each>
          </View>
        </View>
      )}
    </If>
  );
}

/** 「已允许 · 撤回」条:约 2 秒,点「撤回」卡片回来、什么都没发出去。 */
export function UndoBar(props: { verb: string; who?: string; onUndo: () => void; dark?: boolean }) {
  return (
    <View testID="undo-bar" class="flex-row items-center gap-2 rounded-full bg-primary py-1.5 pl-4 pr-1.5 shadow-lg">
      <Icon name="check" size={16} color="primary-foreground" />
      {/* 先写做了什么(大字号截断时也看得到),再写是谁 */}
      <Text maxFontSizeMultiplier={1.3} class="truncate flex-1 text-sm font-medium text-primary-foreground">
        {props.verb}
        {props.who ? ` · ${props.who}` : ""}
      </Text>
      <Button testID="undo" onPress={props.onUndo} class="h-9 items-center justify-center rounded-full px-3.5 active:opacity-60">
        <Text maxFontSizeMultiplier={1.3} class="text-sm font-semibold text-primary-foreground underline">{t().chat.undo}</Text>
      </Button>
    </View>
  );
}

/** 撤回期过后、在撤回条的位置:「正在送…」(电脑超过 SENDING_SHOW_MS 还没回话才显示,网快时不闪)→「已送到 · 名字」。
 *  灰底:主色底的撤回条表示「还能撤回」,换成灰底就是已经撤不回了。不用绿(绿只给 git)。 */
export function DeliveryBar(props: { d: Delivery }) {
  const shown = signal(props.d.state === "done");
  if (!shown()) {
    const timer = setTimeout(() => shown.set(true), SENDING_SHOW_MS);
    cleanup(() => clearTimeout(timer));
  }
  return (
    <If when={shown() || props.d.state === "done"}>
      <DeliveryPill d={props.d} />
    </If>
  );
}

function DeliveryPill(props: { d: Delivery }) {
  const m = createMotion({ enter: "fadeIn", duration: 160 });
  const done = () => props.d.state === "done";
  return (
    <View testID={done() ? "delivered" : "sending"} class="h-12 flex-row items-center gap-2 self-center rounded-full bg-secondary px-4 shadow-sm" style={m.style}>
      <If when={done()} else={<View class="size-2 rounded-full bg-muted-foreground" style={createMotion({ enter: "breathe" }).style} />}>
        <Icon name="check" size={16} color="muted-foreground" />
      </If>
      <Text maxFontSizeMultiplier={1.3} class="truncate shrink text-sm font-medium text-secondary-foreground">
        {done() ? t().home.delivered(props.d.who) : t().home.sending(props.d.who)}
      </Text>
    </View>
  );
}
