// gtree 手机端原型的外壳:导航栈 + 根页面的三个分区(底部标签栏)+ 模拟推送横幅 + 语音派活面板。
import { createAnimatedValue, createMotion, effect, lifecycle, mount, signal, Text, View } from "nsh";
import { Button, NavPage, NavStack } from "nsh/base";
import { nav } from "./nav";
import { openAgent } from "./pages/open";
import { AllAgentsTab } from "./pages/AllAgents";
import { ChangesPage, DiffPage } from "./pages/Changes";
import { ConflictPage } from "./pages/Conflict";
import { SettingsTab } from "./pages/Settings";
import { SimulatorPage } from "./pages/Simulator";
import { LazyTerminalPage } from "./pages/lazy";
import { ChatPage } from "./pages/Chat";
import { NewTaskSheet } from "./pages/NewTask";
import { WaitingTab } from "./pages/Waiting";
import { GuidePage, PairPage, SwitchPage } from "./pages/Guide";
import { boot, onLifecycle } from "./remote/boot";
import { connReasons, connState, currentScreen, isDemo, isRemote, routeNote } from "./source";
import { agentById, allAgents, bringToFront, waitingQueue } from "./store";
import { currentTab, setTab } from "./tabs";
import { ImageViewerHost } from "./ui/image-viewer";
import { Icon } from "./ui/kit";
import { bindOverlayKeys } from "./ui/overlay";
import { ToastHost } from "./ui/toast";
import type { IconName } from "./ui/icons";
import { t } from "./i18n";

const newTaskOpen = signal(false);
/** 模拟的推送横幅(真实版本是系统推送,点开落到同一个地方:那一张卡 / 那个页面,第 20 条)。 */
type BannerKind = "conflict" | "waiting";
const banner = signal<{ n: number; kind: BannerKind } | null>(null);
let bannerSeq = 0;
let bannerTimer: ReturnType<typeof setTimeout> | undefined;
function showBanner(kind: BannerKind) {
  banner.set({ n: ++bannerSeq, kind });
  if (bannerTimer) clearTimeout(bannerTimer);
  // 几秒后自己收起;也能往上滑掉
  bannerTimer = setTimeout(() => banner.set(null), 5000);
}
function closeBanner() {
  if (bannerTimer) clearTimeout(bannerTimer);
  banner.set(null);
}

/** 点了横幅:直接到它说的那件事。 */
function openBanner(kind: BannerKind) {
  closeBanner();
  if (kind === "conflict") {
    const top = nav.routes().at(-1);
    if (!(top?.name === "conflict" && top.id === "session")) nav.push({ name: "conflict", id: "session" });
    return;
  }
  // 「pricing-v2 在等你」:回到「等你」,那一张挪到最前面
  if (agentById("pricing")?.ask) {
    nav.popToRoot();
    setTab(0);
    bringToFront("pricing");
  } else openAgent(agentById("pricing"));
}

function Home() {
  return (
    <NavPage title="gtree" headerVisible={false}>
      <View class="flex-1 bg-background">
        <View class="flex-1">
          <If when={currentTab() === 0}>
            <WaitingTab onNewTask={() => newTaskOpen.set(true)} />
          </If>
          <If when={currentTab() === 1}>
            <AllAgentsTab onNewTask={() => newTaskOpen.set(true)} />
          </If>
          <If when={currentTab() === 2}>
            <SettingsTab onBanner={showBanner} />
          </If>
        </View>
        <TabBar />
      </View>
    </NavPage>
  );
}

// testID 用固定的英文 id(文字随语言变)
const TABS: { id: string; label: () => string; icon: IconName }[] = [
  { id: "waiting", label: () => t().home.tabWaiting, icon: "inbox" },
  { id: "all", label: () => t().home.tabAll, icon: "layout-dashboard" },
  { id: "settings", label: () => t().home.tabSettings, icon: "settings" },
];

function TabBar() {
  const working = () => allAgents().filter((a) => a.status === "working").length;
  return (
    <View class="flex-row border-t border-border bg-background pb-[env(safe-area-inset-bottom)]">
      <Each of={TABS}>
        {(tab, i) => (
          <Button
            testID={`tab-${tab().id}`}
            onPress={() => setTab(i())}
            selected={currentTab() === i()}
            accessibilityLabel={tab().label()}
            class="h-14 flex-1 items-center justify-center gap-0.5 active:opacity-60"
          >
            <View class="relative">
              <Icon name={tab().icon} size={24} color={currentTab() === i() ? "foreground" : "muted-foreground"} stroke={currentTab() === i() ? 2.2 : 1.8} />
              <If when={i() === 0 && waitingQueue().length > 0}>
                <View class="absolute -right-2.5 -top-1.5 h-4 min-w-4 items-center justify-center rounded-full bg-danger px-1">
                  <Text maxFontSizeMultiplier={1.2} class="text-[10px] font-bold text-on-danger">{waitingQueue().length}</Text>
                </View>
              </If>
              <If when={i() === 1 && working() > 0}>
                <View class="absolute -right-1 -top-0.5 size-2 rounded-full bg-ai" />
              </If>
            </View>
            <Text maxFontSizeMultiplier={1.4} class={`text-[11px] ${currentTab() === i() ? "font-semibold text-foreground" : "text-muted-foreground"}`}>{tab().label()}</Text>
          </Button>
        )}
      </Each>
    </View>
  );
}

/** App 内横幅:从页头下面滑出来(不盖住页头),5 秒后自己收起,往上滑可关掉。 */
function Banner(props: { kind: BannerKind }) {
  const m = createMotion({ enter: "fadeInDown", duration: 320 });
  const y = createAnimatedValue(0);
  const conflict = props.kind === "conflict";
  return (
    <View
      testID="banner-wrap"
      class="absolute inset-x-0 top-0 px-3 pt-[calc(env(safe-area-inset-top)+64px)]"
      style={{ translate: [0, y] }}
      pan={{ y }}
      onPanEnd={(e) => {
        const projected = (e.value?.y ?? 0) + e.velocity.y * 0.2;
        if (projected < -40) void y.timing(-220, { duration: 180, easing: "easeIn" }).then(closeBanner);
        else void y.spring(0, { velocity: e.velocity.y });
      }}
    >
      <View style={m.style}>
      <Button
        testID="banner"
        onPress={() => openBanner(props.kind)}
        // 实底:毛玻璃在网页上不生效,半透明的底会让下面卡片的字透上来、和横幅的字叠在一起
        class="flex-row gap-3 rounded-2xl border border-border bg-popover p-3.5 shadow-lg active:opacity-90"
      >
        <View class="size-9 items-center justify-center rounded-xl bg-muted">
          <Icon name={conflict ? "triangle-alert" : "bell"} size={20} color={conflict ? "warn" : "danger"} />
        </View>
        <View class="flex-1 gap-0.5">
          <View class="flex-row items-center justify-between gap-2">
            <Text maxFontSizeMultiplier={1.3} class="truncate flex-1 text-sm font-semibold text-foreground">{conflict ? t().home.bannerConflictTitle : t().home.bannerWaitingTitle("pricing-v2")}</Text>
            <Text maxFontSizeMultiplier={1.3} class="text-xs text-muted-foreground">{t().common.justNow}</Text>
          </View>
          <If
            when={conflict}
            else={
              <Text maxFontSizeMultiplier={1.3} class="line-clamp-2 text-sm leading-5 text-foreground">
                {t().home.bannerWaitingBody("feat/pricing-v2")}
              </Text>
            }
          >
            <Text maxFontSizeMultiplier={1.3} class="line-clamp-2 text-sm leading-5 text-foreground">
              {t().home.bannerConflictBody("gtravel", "login-page", "api-session")}<Text class="font-mono">src/auth/session.ts</Text>
            </Text>
          </If>
        </View>
      </Button>
      <View class="mt-1.5 h-1 w-9 self-center rounded-full bg-border" />
      </View>
    </View>
  );
}

/** 顶部一条细提示:断线重连时显示,不弹框、不挡操作(第 9 条)。连续连不上时后面带「原因」,点了才展开每条路的情况
 *  (以前原因是一块浮层,直接盖在卡片头上)。 */
function ReconnectHint() {
  // 放在组件里:断线提示每次出现都从收起开始;原因清空(这条路又通了 / 刚开始重试)时也收起,下次断线不会直接展开盖住卡片头
  const whyOpen = signal(false);
  effect(() => {
    if (!connReasons().length) whyOpen.set(false);
  });
  return (
    <View class="absolute inset-x-0 top-0 items-center pt-[env(safe-area-inset-top)]" style={{ zIndex: 80, pointerEvents: connReasons().length ? "box-none" : "none" }}>
      <Button
        testID="reconnecting"
        onPress={() => connReasons().length && whyOpen.set(!whyOpen())}
        class="mx-4 mt-1 max-w-[340px] flex-row items-center gap-1.5 rounded-2xl bg-muted px-3 py-1 shadow-sm"
      >
        <View class="size-1.5 rounded-full bg-ai" />
        {/* 最多两行(以前一行截断,长的语言看不全) */}
        <Text maxFontSizeMultiplier={1.2} class="line-clamp-2 shrink text-xs leading-4 text-muted-foreground">
          {/* 第一次连(打开 App、先画着缓存)说「正在接上」,断了再连才说「重新连接」 */}
          {connState() === "connecting" ? t().home.connecting : t().home.reconnecting}
          <Text class="font-semibold text-foreground">{connReasons().length > 0 ? ` · ${t().remote.whyTap}` : ""}</Text>
        </Text>
      </Button>
      <If when={whyOpen() && connReasons().length > 0}>
        <View testID="reconnect-reason" class="mx-6 mt-1.5 max-w-[340px] gap-1.5 rounded-xl bg-muted px-3 py-2 shadow-sm">
          <Text maxFontSizeMultiplier={1.2} class="text-xs font-semibold text-foreground">{t().remote.whyTitle}</Text>
          <Each of={connReasons()} key={(r) => r.kind}>
            {(r) => (
              <Text maxFontSizeMultiplier={1.2} class="text-xs leading-5 text-muted-foreground">
                <Text class="font-semibold text-foreground">{t().remote.routeName[r().kind]}</Text>
                {t().common.colon}
                {t().remote.reasons[r().reason]}
              </Text>
            )}
          </Each>
        </View>
      </If>
    </View>
  );
}

/** 连上 / 换路时顶上一条细提示「直连 · 局域网」「经中继」,几秒后收起(boot.ts 的 showRouteNote)。 */
function RouteNote() {
  const m = createMotion({ enter: "fadeIn", duration: 200 });
  return (
    <View class="absolute inset-x-0 top-0 items-center pt-[env(safe-area-inset-top)]" style={{ pointerEvents: "none", zIndex: 79 }}>
      <View testID="route-note" class="mx-4 mt-1 max-w-[340px] flex-row items-center gap-1.5 rounded-2xl bg-muted px-3 py-1 shadow-sm" style={m.style}>
        <View class="size-1.5 rounded-full bg-muted-foreground" />
        <Text maxFontSizeMultiplier={1.2} class="line-clamp-2 shrink text-xs leading-4 text-muted-foreground">{routeNote()}</Text>
      </View>
    </View>
  );
}

function App() {
  bindOverlayKeys();
  void boot();
  // App 的前后台(nsh 的 lifecycle):回到前台按离开多久重连 / 快速探活(网页版用页面宿主的 visible / hidden,boot.ts 里分开)
  effect(() => onLifecycle(lifecycle()));
  return (
    <View class="flex-1 bg-background">
      <If when={["guide", "badkey", "desktop_old", "phone_old"].includes(currentScreen())}>
        <GuidePage issue={currentScreen() === "guide" ? undefined : (currentScreen() as "badkey" | "desktop_old" | "phone_old")} />
      </If>
      <If when={currentScreen() === "switch"}>
        <SwitchPage />
      </If>
      <If when={currentScreen() === "pending" || currentScreen() === "denied"}>
        <PairPage denied={currentScreen() === "denied"} />
      </If>
      <If when={isDemo() || isRemote()}>
        <Main />
      </If>
      <ToastHost />
    </View>
  );
}

let demoBannerArmed = false;
function Main() {
  // 演示:打开 4 秒后来一条「在改同一个文件」的推送(真连时没有这个)
  if (isDemo() && !demoBannerArmed) {
    demoBannerArmed = true;
    setTimeout(() => showBanner("conflict"), 4000);
  }
  return (
    <View class="flex-1 bg-background">
      <NavStack state={nav} class="flex-1">
        {(route) => {
          switch (route.name) {
            case "home":
              return <Home />;
            case "chat":
              return <ChatPage id={route.id} />;
            case "terminal":
              return <LazyTerminalPage id={route.id} />;
            case "changes":
              return <ChangesPage id={route.id} />;
            case "diff":
              return <DiffPage id={route.id} path={route.path} />;
            case "conflict":
              return <ConflictPage id={route.id} />;
            case "simulator":
              return <SimulatorPage id={route.id} />;
          }
        }}
      </NavStack>
      <Each of={banner() ? [banner()!] : []} key={(b) => b.n}>{(b) => <Banner kind={b().kind} />}</Each>
      <NewTaskSheet open={newTaskOpen()} onClose={() => newTaskOpen.set(false)} />
      <ImageViewerHost />
      <If when={isRemote() && connState() !== "online"}>
        <ReconnectHint />
      </If>
      <If when={isRemote() && connState() === "online" && routeNote() !== ""}>
        <RouteNote />
      </If>
    </View>
  );
}

mount(App);
