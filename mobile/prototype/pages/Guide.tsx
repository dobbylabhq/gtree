// 引导页:还没连过电脑(或连接码不对)时的第一屏。一件事:扫电脑上的二维码;另有「先看看演示」。
import { cleanup, Clipboard, createAnimatedValue, createMotion, signal, Text, View } from "nsh";
import { t } from "../i18n";
import { toast } from "../ui/toast";
import { Btn, Icon } from "../ui/kit";
import { connectFromLink, resolveSwitch, retryPairing, runningInApp, startDemo, switchInfo } from "../remote/boot";

/** 「粘贴连接地址」:电脑设置里「复制」的链接。iPhone 主屏幕上的网页扫不了码(相机总在 Safari 里打开),靠它连。 */
async function pasteLink() {
  let text = "";
  try {
    text = await Clipboard.readText();
  } catch {
    /* 没给读剪贴板 */
  }
  if (!(await connectFromLink(text || ""))) toast(t().guide.pasteEmpty, { icon: "triangle-alert", ms: 3200 });
}
import { pairCheck, pairComputerName, pairLimited } from "../source";

/** 引导页上要说明的问题:连接码不对 / 电脑上的 gtree 太旧 / 手机这边太旧(两边协议版本不兼容)。 */
type Issue = "badkey" | "desktop_old" | "phone_old";
function issueText(i: Issue): [string, string] {
  const g = t().guide;
  if (i === "badkey") return [g.badkeyTitle, g.badkeyBody];
  if (i === "desktop_old") return [g.desktopOldTitle, g.desktopOldBody];
  // App 和网页说法不同:App 要去更新,网页重新扫码就是最新的
  return runningInApp() ? [g.app.phoneOldTitle, g.app.phoneOldBody] : [g.phoneOldTitle, g.phoneOldBody];
}

/** App 引导页点了「扫电脑上的二维码」:展开怎么扫(App 里没有自己的扫码界面,用系统相机扫,认出 gtree:// 就打开 App)。 */
const showSteps = signal(false);

export function GuidePage(props: { issue?: Issue }) {
  const m = createMotion({ enter: "fadeInUp", duration: 320 });
  const issue = props.issue;
  return (
    <View class="flex-1 bg-background pb-[env(safe-area-inset-bottom)] pt-[env(safe-area-inset-top)]" style={m.style}>
      <View class="flex-1 items-center justify-center gap-3 px-10">
        <View class="mb-2 size-20 items-center justify-center rounded-full bg-muted">
          <Icon name={issue ? "triangle-alert" : "laptop"} size={36} stroke={2} color={issue === "badkey" ? "danger" : issue ? "warn" : "muted-foreground"} />
        </View>
        <Text testID="guide-title" class="text-center text-xl font-bold text-foreground">
          {issue ? issueText(issue)[0] : t().guide.title}
        </Text>
        <Text class="text-center text-sm leading-6 text-muted-foreground">
          {issue ? issueText(issue)[1] : runningInApp() ? t().guide.app.body : t().guide.body}
        </Text>
        {/* 原来写「手机和电脑要在同一个网络里」:电脑上开了「中继」时并不需要,和设置里「不在同一个网络也能连」打架 */}
        <If when={!issue}>
          <Text class="text-center text-xs leading-5 text-muted-foreground">{runningInApp() ? t().guide.app.relayHint : t().guide.relayHint}</Text>
        </If>
        <If when={runningInApp() && showSteps()}>
          <View testID="guide-scan-steps" class="mt-2 flex-row gap-2.5 rounded-xl bg-muted px-3.5 py-3">
            <Icon name="camera" size={18} color="muted-foreground" />
            <Text class="flex-1 text-sm leading-5 text-foreground">{t().guide.app.scanSteps}</Text>
          </View>
        </If>
      </View>
      <View class="gap-2 px-6 pb-6">
        <If when={issue === "desktop_old"}>
          <Btn testID="guide-retry" tone="primary" size="lg" label={t().guide.retry} onPress={retryPairing} />
        </If>
        <If when={runningInApp() && issue !== "desktop_old"}>
          <Btn testID="guide-scan" tone="primary" size="lg" icon="camera" label={t().guide.app.scan} onPress={() => showSteps.set(true)} />
        </If>
        <Btn testID="guide-paste" tone="secondary" size="lg" label={t().guide.paste} onPress={() => void pasteLink()} />
        <Btn testID="guide-demo" tone="secondary" size="lg" label={t().guide.demo} onPress={startDemo} />
        <Text class="text-center text-xs text-muted-foreground">{t().guide.demoNote}</Text>
      </View>
    </View>
  );
}

/** 换电脑确认页:新链接要把手机换到另一台电脑(连接码不同)。默认(主按钮)是保持原来的 —— 别人发来的链接也会走到这里。 */
export function SwitchPage() {
  const m = createMotion({ enter: "fadeInUp", duration: 320 });
  const info = switchInfo();
  return (
    <View class="flex-1 bg-background pb-[env(safe-area-inset-bottom)] pt-[env(safe-area-inset-top)]" style={m.style}>
      <View class="flex-1 items-center justify-center gap-3 px-10">
        <View class="mb-2 size-20 items-center justify-center rounded-full bg-muted">
          <Icon name="triangle-alert" size={36} stroke={2} color="warn" />
        </View>
        <Text testID="switch-title" class="text-center text-xl font-bold text-foreground">{t().guide.switchTitle}</Text>
        <Text class="text-center text-sm leading-6 text-muted-foreground">
          {t().guide.switchBody(info?.oldName ?? t().guide.oldComputer, info?.via ?? "?")}
        </Text>
        <Text class="text-center text-sm leading-6 text-warn">
          {t().guide.switchWarn}
        </Text>
      </View>
      <View class="gap-2 px-6 pb-6">
        <Btn testID="switch-keep" tone="primary" size="lg" label={t().guide.switchKeep(info?.oldName ?? t().guide.oldComputer)} onPress={() => void resolveSwitch(false)} />
        <Btn testID="switch-accept" tone="secondary" size="lg" label={t().guide.switchAccept} onPress={() => void resolveSwitch(true)} />
        <Text class="text-center text-xs text-muted-foreground">{t().guide.switchNote}</Text>
      </View>
    </View>
  );
}

/** 配对页:连接码对了,但这台手机还要电脑上点一次「允许」(pending),或被电脑拒绝(denied)。 */
export function PairPage(props: { denied: boolean }) {
  const m = createMotion({ enter: "fadeInUp", duration: 320 });
  // 轻微的呼吸:一个小点慢慢明暗(只在等待页)
  const glow = createAnimatedValue(0.25);
  let on = true;
  let up = true;
  const beat = () => {
    if (!on) return;
    void glow.timing(up ? 1 : 0.25, { duration: 900, easing: "easeInOut" }).then(() => {
      up = !up;
      beat();
    });
  };
  if (!props.denied) beat();
  cleanup(() => (on = false));
  return (
    <View class="flex-1 bg-background pb-[env(safe-area-inset-bottom)] pt-[env(safe-area-inset-top)]" style={m.style}>
      <View class="flex-1 items-center justify-center gap-3 px-10">
        <View class="mb-2 size-20 items-center justify-center rounded-full bg-muted">
          <If when={props.denied} else={<View class="size-5 rounded-full bg-ai" style={{ opacity: glow }} />}>
            <Icon name="triangle-alert" size={36} stroke={2} color="danger" />
          </If>
        </View>
        <Text testID="pair-title" class="text-center text-xl font-bold text-foreground">
          {props.denied ? t().guide.deniedTitle : pairLimited() ? t().guide.limitedTitle : t().guide.pendingTitle}
        </Text>
        <Text class="text-center text-sm leading-6 text-muted-foreground">
          {props.denied
            ? t().guide.deniedBody(pairComputerName())
            : pairLimited()
              ? t().guide.limitedBody(pairComputerName())
              : t().guide.pendingBody(pairComputerName())}
        </Text>
        <If when={!props.denied && !pairLimited() && pairCheck() !== ""}>
          <View class="mt-2 items-center gap-1">
            <Text class="text-xs text-muted-foreground">{t().guide.checkCode}</Text>
            <Text testID="pair-check" class="font-mono text-3xl font-bold tracking-widest text-foreground">
              {pairCheck()}
            </Text>
          </View>
        </If>
      </View>
      <If when={props.denied}>
        <View class="gap-2 px-6 pb-6">
          <Btn testID="pair-retry" tone="primary" size="lg" label={t().guide.pairRetry} onPress={retryPairing} />
        </View>
      </If>
    </View>
  );
}
