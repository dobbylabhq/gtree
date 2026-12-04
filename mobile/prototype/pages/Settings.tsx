// 设置:连到哪台电脑、推送什么;最底下「仅原型」一节用来重放演示(真 App 里没有)。
import { effect, type JSX, Scroll, signal, Text, View } from "nsh";
import { Button, Switch } from "nsh/base";
import { currentRemote, disconnect, previousComputer, switchBack } from "../remote/boot";
import { pushView, refreshPush, setPushOn, type PushSupport } from "../remote/push";
import { computerName, connReason, connRoute, connState, isRemote } from "../source";
import { resetAll } from "../store";
import { setTab } from "../tabs";
import { Btn, Icon, PageHeader, SectionLabel } from "../ui/kit";
import { lang, langPref, setLangPref, t, type LangPref } from "../i18n";

/** 上一台电脑(换过电脑才有),设置里「切回」用。 */
const prevComputer = signal<string | undefined>(undefined);

/** 「断开这台电脑」点了之后先就地展开确认(断开要重新扫码,别一点就断)。 */
const confirmDisconnect = signal(false);

const pushWaiting = signal(true);
const pushConflict = signal(true);
const pushDone = signal(false);

/** 连着时走的路:近的(局域网 / Tailscale)不耗中继额度,在外面才走中继。 */
const routeText = (r: "lan" | "tailscale" | "relay") =>
  r === "tailscale" ? t().settings.routeTailscale : r === "relay" ? t().settings.routeRelay : t().settings.routeLan;

export function SettingsTab(props: { onBanner: (kind: "conflict" | "waiting") => void }) {
  // 换过电脑(连上的电脑名变了)就重读一次「上一台」
  effect(() => {
    computerName();
    if (isRemote()) void previousComputer().then((n) => prevComputer.set(n));
  });
  return (
    <View class="flex-1 bg-background">
      <PageHeader large title={t().settings.title} />
      <Scroll class="flex-1" contentClass="pb-10">
        <SectionLabel>{t().settings.computer}</SectionLabel>
        <Group>
          <View class="flex-row items-center gap-3 px-4 py-3.5">
            <Icon name="laptop" size={22} />
            <View class="flex-1">
              <Text testID="computer-name" class="text-base text-foreground">{isRemote() ? computerName() : t().settings.demoComputer}</Text>
              <Text class="text-xs text-muted-foreground">
                {isRemote()
                  ? connState() === "online"
                    ? routeText(connRoute() || "lan")
                    : connReason() || t().settings.reconnecting
                  : t().settings.demoConn}
              </Text>
            </View>
          </View>
          <Row label={t().settings.codeStays} muted />
          <If when={isRemote() && prevComputer()}>
            {(name) => <PressRow action testID="switch-back" label={t().settings.switchBack(String(name()))} onPress={() => void switchBack().then(() => void previousComputer().then((n) => prevComputer.set(n)))} />}
          </If>
          <If when={isRemote()}>
            <If
              when={confirmDisconnect()}
              else={<PressRow action testID="disconnect" label={t().settings.disconnect} onPress={() => confirmDisconnect.set(true)} />}
            >
              <DisconnectConfirm />
            </If>
          </If>
        </Group>

        <LanguagePicker />

        <If when={!isRemote()}>
        <SectionLabel>{t().settings.push}</SectionLabel>
        <Group>
          <ToggleRow label={t().settings.pushWaiting} checked={pushWaiting()} onChange={(v) => pushWaiting.set(v)} />
          <ToggleRow label={t().settings.pushConflict} checked={pushConflict()} onChange={(v) => pushConflict.set(v)} />
          <ToggleRow label={t().settings.pushDone} checked={pushDone()} onChange={(v) => pushDone.set(v)} last />
        </Group>

        </If>

        <If when={isRemote()}>
          <RemotePush />
          <Text class="px-5 pt-4 text-xs leading-5 text-muted-foreground">
            {t().settings.e2eNote}
          </Text>
        </If>
        <If when={!isRemote()}>
        <SectionLabel>{t().settings.protoSection}</SectionLabel>
        <Group>
          <PressRow first action label={t().settings.simPushWaiting} onPress={() => props.onBanner("waiting")} testID="sim-push-waiting" />
          <PressRow action label={t().settings.simPushConflict} onPress={() => props.onBanner("conflict")} testID="sim-push-conflict" />
          <PressRow
            action
            label={t().settings.resetCards}
            onPress={() => {
              resetAll();
              setTab(0);
            }}
          />
          <PressRow action testID="to-guide" label={t().settings.toGuide} onPress={() => void disconnect(false)} />
        </Group>
        <Text class="px-5 pt-3 text-xs leading-5 text-muted-foreground">
          {t().settings.protoNote}
        </Text>
        </If>
      </Scroll>
    </View>
  );
}

/** 为什么开不了推送:一句话说清怎么办。 */
function why(s: PushSupport): string {
  const x = t().settings;
  switch (s) {
    case "ios-home":
      return x.whyIosHome;
    case "insecure":
      return x.whyInsecure;
    case "none":
      return x.whyNone;
    case "nohost":
      return x.whyNohost;
    case "computer":
      return x.whyComputer;
    default:
      return "";
  }
}

/** 「推送」一节(真连):有 agent 停下来等你(授权 / 提问)、委派等你批准时,电脑直接推到这台手机;手机正开着看时不推。 */
function RemotePush() {
  void refreshPush(currentRemote());
  const v = () => pushView();
  return (
    <>
      <SectionLabel>{t().settings.push}</SectionLabel>
      <Group>
        <If
          when={v().support === "ok"}
          else={
            <View class="px-4 py-3.5">
              <Text class="text-base text-foreground">{t().settings.pushRemoteLabel}</Text>
              <Text testID="push-why" class="pt-1 text-xs leading-5 text-muted-foreground">
                {v().support === "unknown" ? t().settings.pushChecking : why(v().support)}
              </Text>
            </View>
          }
        >
          <ToggleRow
            label={t().settings.pushRemoteLabel}
            checked={v().on}
            onChange={(on) => void setPushOn(currentRemote(), on)}
            last
          />
        </If>
      </Group>
      <Text testID="push-note" class="px-5 pt-2 text-xs leading-5 text-muted-foreground">
        {v().error ||
          (v().denied
            ? t().settings.pushDenied
            : v().support === "ok"
              ? t().settings.pushOkNote
              : "")}
      </Text>
    </>
  );
}

/** 断开前的二次确认:就地展开在这一行,说清后果;「断开」不可逆,用危险样式,「取消」在左。 */
function DisconnectConfirm() {
  return (
    <View testID="disconnect-confirm" class="gap-3 border-t border-border px-4 py-3.5">
      <Text class="text-base font-semibold text-foreground">{t().settings.disconnectTitle}</Text>
      <Text class="text-sm leading-5 text-muted-foreground">
        {t().settings.disconnectBody}
      </Text>
      <View class="flex-row gap-2">
        <Btn testID="disconnect-cancel" grow label={t().common.cancel} onPress={() => confirmDisconnect.set(false)} />
        <Btn
          testID="disconnect-confirm-btn"
          grow
          tone="danger"
          label={t().settings.disconnectBtn}
          onPress={() => {
            confirmDisconnect.set(false);
            void disconnect();
          }}
        />
      </View>
    </View>
  );
}

/** 语言:跟随手机 / English / 日本語 / 中文。语言名用各自的语言写,不随界面翻(看不懂当前界面的人也找得到自己的)。 */
const LANG_CHOICES: { id: LangPref; name?: string }[] = [
  { id: "auto" },
  { id: "en", name: "English" },
  { id: "ja", name: "日本語" },
  { id: "zh", name: "中文" },
];
function LanguagePicker() {
  return (
    <>
      {/* 不是英文界面时标题后面带上「Language」,切错了语言也认得出这一节 */}
      <SectionLabel>{lang() === "en" ? t().settings.language : `${t().settings.language} · Language`}</SectionLabel>
      <Group>
        <Each of={LANG_CHOICES}>
          {(c, i) => (
            <Button
              testID={`lang-${c().id}`}
              onPress={() => setLangPref(c().id)}
              selected={langPref() === c().id}
              accessibilityLabel={c().name ?? t().settings.langAuto}
              class={`min-h-12 flex-row items-center px-4 py-3 active:bg-muted ${i() === 0 ? "" : "border-t border-border"}`}
            >
              <Text class="flex-1 text-base text-foreground">{c().name ?? t().settings.langAuto}</Text>
              <If when={langPref() === c().id}>
                <Icon name="check" size={18} color="primary" />
              </If>
            </Button>
          )}
        </Each>
      </Group>
    </>
  );
}

function Group(props: { children: JSX.Element }) {
  return <View class="mx-4 overflow-hidden rounded-(--radius) border border-border bg-card">{props.children}</View>;
}

function Row(props: { label: string; muted?: boolean }) {
  return (
    <View class="border-t border-border px-4 py-3">
      <Text class={`text-sm ${props.muted ? "text-muted-foreground" : "text-foreground"}`}>{props.label}</Text>
    </View>
  );
}

/** 一行可点的:分隔线画在上面(`first` 不画),和 Row 一致 —— 原来画在下面,「代码只在电脑上…」和「断开这台电脑」之间没有线。
 *  `action`:点了就做(断开、切回),不是进下一页,不画「›」。 */
function PressRow(props: { label: string; onPress: () => void; first?: boolean; action?: boolean; testID?: string }) {
  return (
    <Button testID={props.testID} onPress={props.onPress} class={`min-h-12 flex-row items-center px-4 py-3 active:bg-muted ${props.first ? "" : "border-t border-border"}`}>
      <Text class="flex-1 text-base text-foreground">{props.label}</Text>
      <If when={!props.action}>
        <Icon name="chevron-right" size={16} color="muted-foreground" />
      </If>
    </Button>
  );
}

/** 一行开关:文字在左、开关在右(开关只是轨道 + 圆点,文字不放进 Switch 里,免得布局把开关挤到左边压住字)。 */
function ToggleRow(props: { label: string; checked: boolean; onChange: (v: boolean) => void; last?: boolean }) {
  return (
    <View class={`flex-row items-center gap-3 px-4 py-3 ${props.last ? "" : "border-b border-border"}`}>
      <Text class="flex-1 text-base text-foreground">{props.label}</Text>
      <Switch
        checked={props.checked}
        onChange={({ checked }) => props.onChange(checked)}
        accessibilityLabel={props.label}
        class="flex-none"
        trackClass="h-7 w-12 justify-center rounded-full bg-input p-0.5 transition-colors duration-200 checked:bg-primary"
        thumbClass="size-6 rounded-full bg-thumb shadow-sm transition-transform duration-200 checked:translate-x-5 checked:bg-primary-foreground"
      />
    </View>
  );
}
