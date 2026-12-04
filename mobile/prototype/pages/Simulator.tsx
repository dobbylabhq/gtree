// 模拟器:agent 在测的 iOS 模拟器画面推到手机上,手指点哪儿就是在模拟器里点哪儿。
// 原型里画面是占位的假 App(结账页),点击只画一个落点并记一行。
import { createMotion, signal, Text, View } from "nsh";
import { NavPage } from "nsh/base";
import { agentById } from "../store";
import { Btn, Icon, PageHeader } from "../ui/kit";
import { t } from "../i18n";

interface Tap {
  id: number;
  x: number;
  y: number;
}

export function SimulatorPage(props: { id: string }) {
  const a = () => agentById(props.id);
  const taps = signal<Tap[]>([]);
  const log = signal<string[]>([t().misc.simLog1, t().misc.simLog2]);
  const paused = signal(false);
  let n = 0;

  const tap = (x: number, y: number) => {
    if (paused()) return;
    const tp = { id: ++n, x, y };
    taps.update((l) => [...l.slice(-3), tp]);
    log.update((l) => [t().misc.simYouTapped, ...l].slice(0, 4));
    setTimeout(() => taps.update((l) => l.filter((p) => p.id !== tp.id)), 700);
  };

  return (
    <NavPage title={t().misc.simTitle} headerVisible={false}>
      <View class="flex-1 bg-background">
        <PageHeader back title="iPhone 16 · iOS 18.4" subtitle={t().misc.simUsing(a()?.worktree ?? "")} />
        <View class="flex-1 items-center justify-center px-6 py-4">
          {/* 设备画面:比例 9:19.5,按可用高度缩放 */}
          <View style={{ aspectRatio: 9 / 19.5 }} class="h-full max-w-full overflow-hidden rounded-[36px] border-4 border-foreground/80 bg-card">
            <View
              testID="sim-screen"
              class="flex-1"
              onPress={(e) => tap(e.position.x, e.position.y)}
            >
              <FakeCheckout />
              <Each of={taps()} key={(t) => t.id}>
                {(t) => <TapDot x={t().x} y={t().y} />}
              </Each>
            </View>
          </View>
        </View>
        <View class="gap-3 border-t border-border px-4 pb-[calc(env(safe-area-inset-bottom)+8px)] pt-3">
          <View class="gap-1">
            <Each of={log()}>
              {(l, i) => (
                <Text class={`truncate text-xs ${i() === 0 ? "text-foreground" : "text-muted-foreground"}`}>
                  {l()}
                </Text>
              )}
            </Each>
          </View>
          <View class="flex-row gap-2">
            <Btn grow icon="hand" label={paused() ? t().misc.simHandBack : t().misc.simTakeOver} onPress={() => paused.update((p) => !p)} />
            <Btn grow icon="pause" label={t().misc.simPause} onPress={() => log.update((l) => [t().misc.simPaused, ...l].slice(0, 4))} />
          </View>
        </View>
      </View>
    </NavPage>
  );
}

function TapDot(props: { x: number; y: number }) {
  const m = createMotion({ enter: { duration: 600, keyframes: { opacity: [0.9, 0], scale: [0.4, 1.6] } } });
  return (
    <View
      class="absolute size-12 rounded-full border-2 border-ai bg-ai/20"
      style={{ left: props.x - 24, top: props.y - 24, ...m.style, pointerEvents: "none" }}
    />
  );
}

/** 占位画面:gtravel 的结账页。只有形状,不是真的 App。 */
function FakeCheckout() {
  return (
    <View class="flex-1 gap-3 bg-background px-4 pt-10" style={{ pointerEvents: "none" }}>
      <View class="flex-row items-center justify-between">
        <Icon name="chevron-left" size={18} />
        <Text class="text-sm font-semibold text-foreground">{t().misc.simCheckoutTitle}</Text>
        <View class="size-4" />
      </View>
      <View class="h-24 rounded-xl bg-muted" />
      <View class="gap-1.5 rounded-xl bg-card p-3">
        <Text class="text-xs font-semibold text-foreground">{t().misc.simTrip}</Text>
        <Text class="text-[10px] text-muted-foreground">{t().misc.simDates}</Text>
      </View>
      <View class="gap-2 rounded-xl bg-card p-3">
        <View class="flex-row justify-between">
          <Text class="text-[10px] text-muted-foreground">{t().misc.simRoom}</Text>
          <Text class="text-[10px] text-foreground">¥ 3,840</Text>
        </View>
        <View class="flex-row justify-between">
          <Text class="text-[10px] text-muted-foreground">{t().misc.simCoupon}</Text>
          <Text class="text-[10px] text-foreground">−¥ 768</Text>
        </View>
        <View class="h-px bg-border" />
        <View class="flex-row justify-between">
          <Text class="text-xs font-semibold text-foreground">{t().misc.simTotal}</Text>
          <Text class="text-xs font-semibold text-foreground">¥ 3,072</Text>
        </View>
      </View>
      <View class="flex-1" />
      <View class="mb-6 h-10 items-center justify-center rounded-full bg-primary">
        <Text class="text-xs font-semibold text-primary-foreground">{t().misc.simPay}</Text>
      </View>
    </View>
  );
}
