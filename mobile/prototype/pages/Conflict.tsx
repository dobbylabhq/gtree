// 在改同一个文件:两个 agent 都在改它。看两边各改了什么,一键给其中一个留话「先等等」。
// 三个做法里给出建议并默认选中,底部主按钮就是选中的那个。
import { createMotion, Scroll, signal, Text, View } from "nsh";
import { Button, NavPage } from "nsh/base";
import { nav } from "../nav";
import { agentById, askToWait, conflictById, noteFor } from "../store";
import { Btn, Icon, PageHeader, StatusDot } from "../ui/kit";
import { DiffLines } from "./Changes";
import { t } from "../i18n";

type Choice = "a" | "b" | "none";

export function ConflictPage(props: { id: string }) {
  const c = () => conflictById(props.id)!;
  const A = () => agentById(c().a)!;
  const B = () => agentById(c().b)!;
  const waiting = () => noteFor(props.id);
  const suggested: Choice = c().suggest.wait === c().a ? "a" : "b";
  const choice = signal<Choice>(suggested);
  const fileName = () => c().file.split("/").pop();
  const options = (): { id: Choice; label: string; hint: string }[] => [
    { id: "a", label: t().misc.conflictWait(A().worktree), hint: t().misc.conflictWaitHint(B().worktree, fileName() ?? "") },
    { id: "b", label: t().misc.conflictWait(B().worktree), hint: t().misc.conflictWaitHint(A().worktree, fileName() ?? "") },
    { id: "none", label: t().misc.conflictLetBe, hint: t().misc.conflictLetBeHint },
  ];
  const go = () => {
    const ch = choice();
    if (ch === "none") nav.pop();
    else askToWait(props.id, ch === "a" ? A().id : B().id);
  };
  const primaryLabel = () => options().find((o) => o.id === choice())!.label;
  return (
    <NavPage title={t().misc.conflictTitle} headerVisible={false}>
      <View class="flex-1 bg-background">
        <PageHeader back title={t().misc.conflictTitle} subtitle={c().file} />
        <Scroll class="flex-1" contentClass="gap-4 p-4 pb-6">
          <View class="flex-row gap-3 rounded-(--radius) border border-warn/40 bg-card p-4">
            <Icon name="triangle-alert" size={20} color="warn" />
            <Text class="flex-1 text-sm leading-5 text-foreground">
              <Text class="font-semibold">{A().worktree}</Text>{t().misc.conflictBoth}<Text class="font-semibold">{B().worktree}</Text>{t().misc.conflictEditing}
              <Text class="font-mono text-warn">{c().file}</Text>{t().misc.conflictWhy}
            </Text>
          </View>

          <Side worktree={A().worktree} doing={A().doing} status={A().status} lines={c().aDiff} onOpen={() => nav.push({ name: "terminal", id: A().id })} />
          <Side worktree={B().worktree} doing={B().doing} status={B().status} lines={c().bDiff} onOpen={() => nav.push({ name: "terminal", id: B().id })} />

          <If when={!waiting()}>
            <View class="gap-2">
              <Text class="px-1 text-xs font-semibold text-muted-foreground">{t().misc.conflictWhat}</Text>
              <View class="overflow-hidden rounded-(--radius) border border-border bg-card">
                <Each of={options()} key={(o) => o.id}>
                  {(o, i) => (
                    <Button
                      testID={`choice-${o().id}`}
                      selected={choice() === o().id}
                      onPress={() => choice.set(o().id)}
                      class={`flex-row items-start gap-3 px-4 py-3 active:bg-muted ${i() > 0 ? "border-t border-border" : ""}`}
                    >
                      <View class={`mt-0.5 size-5 items-center justify-center rounded-full border-2 ${choice() === o().id ? "border-primary" : "border-input"}`}>
                        <If when={choice() === o().id}>
                          <View class="size-2.5 rounded-full bg-primary" />
                        </If>
                      </View>
                      <View class="flex-1 gap-0.5">
                        <View class="flex-row items-center gap-2">
                          <Text class="text-base font-semibold text-foreground">{o().label}</Text>
                          <If when={o().id === suggested}>
                            <Text class="text-xs font-semibold text-muted-foreground">{t().misc.conflictSuggested}</Text>
                          </If>
                        </View>
                        <Text class="text-sm leading-5 text-muted-foreground">{o().id === suggested ? c().suggest.why : o().hint}</Text>
                      </View>
                    </Button>
                  )}
                </Each>
              </View>
            </View>
          </If>
        </Scroll>

        <View class="gap-2 border-t border-border bg-background px-4 pb-[calc(env(safe-area-inset-bottom)+8px)] pt-3">
          <If when={waiting()} else={<Btn testID="conflict-go" tone="primary" size="lg" label={primaryLabel()} onPress={go} />}>
            {(who) => <Sent who={agentById(who())!.worktree} file={fileName() ?? ""} />}
          </If>
        </View>
      </View>
    </NavPage>
  );
}

function Sent(props: { who: string; file: string }) {
  const m = createMotion({ enter: "fadeInUp", duration: 280 });
  return (
    <View testID="note-sent" class="gap-1 rounded-(--radius-control) bg-muted px-4 py-3" style={m.style}>
      <View class="flex-row items-center gap-2">
        <Icon name="check" size={18} />
        <Text class="text-base font-semibold text-foreground">{t().misc.conflictNoteSent(props.who)}</Text>
      </View>
      <Text class="text-sm leading-5 text-muted-foreground">{t().misc.conflictNoteDesc(props.file)}</Text>
    </View>
  );
}

function Side(props: { worktree: string; doing: string; status: "waiting" | "working" | "idle"; lines: string[]; onOpen: () => void }) {
  return (
    <View class="gap-2">
      <Button onPress={props.onOpen} class="flex-row items-center gap-2 px-1 active:opacity-60">
        <StatusDot status={props.status} />
        <Text class="text-base font-semibold text-foreground">{props.worktree}</Text>
        <Text class="truncate flex-1 text-sm text-muted-foreground">
          {props.doing}
        </Text>
        <Icon name="chevron-right" size={16} color="muted-foreground" />
      </Button>
      <DiffLines lines={props.lines} />
    </View>
  );
}
