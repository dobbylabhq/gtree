// 「全部」:按项目分组的所有 agent;红 = 在等你、深青 = 在干活、灰 = 空闲;行上带它和别人的关系。
import { Scroll, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { Agent } from "../data";
import { nav } from "../nav";
import { allAgents, projectNames } from "../store";
import { agentsLoaded, isRemote } from "../source";
import { toast } from "../ui/toast";
import { Icon, PageHeader, SectionLabel, StatusDot, statusLabel } from "../ui/kit";
import { t } from "../i18n";
import { canStartTask } from "./NewTask";

const order = { waiting: 0, working: 1, idle: 2 } as const;

export function AllAgentsTab(props: { onNewTask: () => void }) {
  const groups = () =>
    projectNames().map((p) => ({
      project: p,
      agents: allAgents()
        .filter((a) => a.project === p)
        .sort((x, y) => order[x.status] - order[y.status]),
    }));
  const n = (s: Agent["status"]) => allAgents().filter((a) => a.status === s).length;
  return (
    <View class="flex-1 bg-background">
      <PageHeader
        large
        title={t().home.tabAll}
        subtitle={t().home.allSummary(n("waiting"), n("working"), n("idle"))}
        right={
          <If when={canStartTask()}>
            <Button
              onPress={props.onNewTask}
              testID="new-task"
              class="mr-1 h-10 flex-row items-center gap-1.5 rounded-full bg-secondary px-3.5 active:bg-accent"
            >
              <Icon name="plus" size={18} />
              <Text class="text-sm font-medium text-foreground">{t().task.btn}</Text>
            </Button>
          </If>
        }
      />
      <Scroll class="flex-1" contentClass="pb-8">
        <If when={isRemote() && agentsLoaded() && allAgents().length === 0}>
          <Text testID="no-agents" class="px-8 pt-16 text-center text-sm leading-6 text-muted-foreground">{t().home.noAgents}</Text>
        </If>
        <Each of={groups()} key={(g) => g.project}>
          {(g) => (
            <View>
              <SectionLabel>{g().project}</SectionLabel>
              <View class="mx-4 overflow-hidden rounded-(--radius) border border-border bg-card">
                <Each of={g().agents} key={(a) => a.id}>
                  {(a, i) => <AgentRow agent={a()} first={i() === 0} />}
                </Each>
              </View>
            </View>
          )}
        </Each>
      </Scroll>
    </View>
  );
}

function AgentRow(props: { agent: Agent; first: boolean }) {
  const a = () => props.agent;
  return (
    <Button
      testID={`row-${a().id}`}
      onPress={() =>
        isRemote() && !a().tab
          ? toast(t().home.notInGtree, { icon: "triangle-alert", ms: 2800 })
          : nav.push({ name: "chat", id: a().id })
      }
      class={`flex-row gap-3 px-4 py-3 active:bg-muted ${props.first ? "" : "border-t border-border"}`}
    >
      <View class="pt-1.5">
        <StatusDot status={a().status} size="md" />
      </View>
      <View class="flex-1 gap-0.5">
        <View class="flex-row items-center gap-2">
          <Text class="truncate shrink text-base font-semibold text-foreground">
            {a().worktree}
          </Text>
        </View>
        <Text class={`truncate text-sm ${a().status === "working" ? "text-ai" : "text-muted-foreground"}`}>
          {a().status === "waiting" ? `${a().ask?.title}${t().common.colon}${a().ask?.detail}` : a().doing || statusLabel[a().status]}
        </Text>
        <If when={a().relation}>
          {(r) => (
            <Button
              onPress={() => (r().conflictId ? nav.push({ name: "conflict", id: r().conflictId! }) : undefined)}
              class="mt-1 flex-row items-center gap-1.5 self-start active:opacity-60"
            >
              <Icon name={r().kind === "conflict" ? "triangle-alert" : "message-square-text"} size={13} color={r().kind === "conflict" ? "warn" : "muted-foreground"} />
              <Text class={`truncate text-xs ${r().kind === "conflict" ? "text-warn" : "text-muted-foreground"}`}>
                {r().text}
              </Text>
            </Button>
          )}
        </If>
        <If when={a().simulator}>
          <Button
            onPress={() => nav.push({ name: "simulator", id: a().id })}
            class="mt-1.5 flex-row items-center gap-1.5 self-start rounded-full border border-border px-2.5 py-1 active:bg-muted"
          >
            <Icon name="smartphone" size={13} color="ai" />
            <Text class="text-xs text-ai">{t().home.simulator}</Text>
          </Button>
        </If>
      </View>
      <View class="justify-center">
        <Icon name="chevron-right" size={18} color="muted-foreground" />
      </View>
    </Button>
  );
}
