// 语音派活:说一句「去 gtravel 修一下登录页」→ gtree 找个空着的地方、开会话。
// 原型里不真的听:按住说话后 1.5 秒给出固定的一句。
import { createMotion, signal, Text, View } from "nsh";
import { Button, Sheet } from "nsh/base";
import { trackOverlay } from "../ui/overlay";
import { nav } from "../nav";
import { dispatch } from "../store";
import { Btn, Icon, StatusDot } from "../ui/kit";
import { t } from "../i18n";

type Phase = "idle" | "listening" | "thinking" | "done";

export function VoiceSheet(props: { open: boolean; onClose: () => void }) {
  trackOverlay(() => props.open, props.onClose);
  return (
    <Sheet
      open={props.open}
      onOpenChange={(e) => (e.open ? undefined : props.onClose())}
      closeOnSwipe
      popupClass="rounded-t-3xl bg-card px-5 pt-3 pb-[calc(env(safe-area-inset-bottom)+16px)]"
      backdropClass="bg-scrim"
    >
      <VoiceBody onClose={props.onClose} />
    </Sheet>
  );
}

function VoiceBody(props: { onClose: () => void }) {
  const phase = signal<Phase>("idle");
  const heard = signal("");
  let newId = "";

  const start = () => {
    if (phase() !== "idle") return;
    phase.set("listening");
    const SAID = t().misc.voiceSaid;
    // 字一个个出来,像在听写
    [...SAID].forEach((_, i) => setTimeout(() => heard.set(SAID.slice(0, i + 1)), 250 + i * 90));
    setTimeout(() => phase.set("thinking"), 250 + SAID.length * 90 + 300);
    setTimeout(() => {
      newId = dispatch("gtravel", "login-page-2", t().misc.voiceTask);
      phase.set("done");
    }, 250 + SAID.length * 90 + 1500);
  };

  return (
    <View class="gap-5">
      <View class="h-1 w-10 self-center rounded-full bg-border" />
      <View class="gap-1">
        <Text class="text-lg font-bold text-foreground">{t().misc.voiceTitle}</Text>
        <Text class="text-sm text-muted-foreground">{t().misc.voiceDesc}</Text>
      </View>

      <View class="min-h-16 justify-center rounded-(--radius) bg-muted px-4 py-3">
        <Text class={`text-lg ${heard() ? "text-foreground" : "text-muted-foreground"}`}>{heard() || t().misc.voiceExample}</Text>
      </View>

      <If when={phase() === "thinking"}>
        <View class="flex-row items-center gap-2" style={createMotion({ enter: "fadeIn" }).style}>
          <View class="size-2 rounded-full bg-ai" style={createMotion({ enter: "breathe" }).style} />
          <Text class="text-sm text-ai">{t().misc.voiceFinding}</Text>
        </View>
      </If>

      <If when={phase() === "done"}>
        <Result onClose={props.onClose}
          onOpen={() => {
            props.onClose();
            nav.push({ name: "terminal", id: newId });
          }}
        />
      </If>

      <If when={phase() !== "done"}>
        <View class="items-center gap-2 pb-2">
          <Button
            testID="voice-mic"
            accessibilityLabel={t().misc.voiceMic}
            onPress={start}
            class={`size-20 items-center justify-center rounded-full active:scale-95 transition-transform duration-150 ${phase() === "listening" ? "bg-ai" : "bg-primary"}`}
          >
            <Icon name="mic" size={32} color="primary-foreground" />
          </Button>
          <Text class="text-xs text-muted-foreground">{phase() === "listening" ? t().misc.voiceListening : phase() === "thinking" ? t().misc.voiceHeard : t().misc.voiceTapToSpeak}</Text>
        </View>
      </If>
    </View>
  );
}

function Result(props: { onOpen: () => void; onClose: () => void }) {
  const m = createMotion({ enter: "fadeInUp", duration: 360 });
  // 「在哪做、从哪开始」一般不用管:默认收起,想看再点开
  const more = signal(false);
  return (
    <View class="gap-4" style={m.style}>
      <View class="gap-3 rounded-(--radius) border border-border p-4">
        <Row k={t().misc.voiceProject} v="gtravel" />
        <Row k={t().misc.voiceTodo} v={t().misc.voiceTask} />
        <Button testID="voice-more" onPress={() => more.update((v) => !v)} class="flex-row items-center gap-1 self-start py-0.5 active:opacity-60">
          <Text class="text-sm text-muted-foreground">{t().misc.voiceWhere}</Text>
          <View style={{ rotate: more() ? 180 : 0 }} class="transition-transform duration-200">
            <Icon name="chevron-down" size={14} color="muted-foreground" />
          </View>
        </Button>
        <If when={more()}>
          <View class="gap-3" style={createMotion({ enter: "fadeIn", duration: 200 }).style}>
            <Row k={t().misc.voiceWhereK} v={t().misc.voiceWhereV("login-page-2")} sub={t().misc.voiceWhereSub("login-page")} />
            <Row k={t().misc.voiceFromK} v={t().misc.voiceFromV} />
          </View>
        </If>
        <View class="flex-row items-center gap-2 border-t border-border pt-3">
          <StatusDot status="working" size="md" />
          <Text class="flex-1 text-sm text-ai">{t().misc.voiceStarted}</Text>
        </View>
      </View>
      <View class="flex-row gap-2">
        <Btn grow label={t().misc.voiceOk} onPress={props.onClose} />
        <Btn grow tone="primary" label={t().misc.voiceOpen} icon="terminal" onPress={props.onOpen} testID="voice-open" />
      </View>
    </View>
  );
}

function Row(props: { k: string; v: string; sub?: string }) {
  return (
    <View class="flex-row gap-3">
      <Text class="w-20 text-sm text-muted-foreground">{props.k}</Text>
      <View class="flex-1">
        <Text class="text-sm font-medium text-foreground">{props.v}</Text>
        <If when={props.sub}>
          <Text class="text-xs text-muted-foreground">{props.sub}</Text>
        </If>
      </View>
    </View>
  );
}
