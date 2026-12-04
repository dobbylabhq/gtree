// 改动:文件列表 → 单个文件的 diff(只读,长行横向滚动)。
import { Scroll, Text, View } from "nsh";
import { Button, NavPage } from "nsh/base";
import { nav } from "../nav";
import { agentById } from "../store";
import { Icon, LineCounts, PageHeader, PathText } from "../ui/kit";
import { Thumb } from "../ui/image-viewer";
import { imagesOf, openChange } from "./pictures";
import { t } from "../i18n";

export function ChangesPage(props: { id: string }) {
  const a = () => agentById(props.id);
  const total = () => (a()?.changes ?? []).reduce((s, f) => [s[0] + f.added, s[1] + f.removed], [0, 0]);
  return (
    <NavPage title={t().misc.changesTitle} headerVisible={false}>
      <View class="flex-1 bg-background">
        <PageHeader back title={t().misc.changesTitle} subtitle={t().misc.changesSub(a()?.worktree ?? "", a()?.changes.length ?? 0, total()[0], total()[1])} />
        <Scroll class="flex-1" contentClass="p-4">
          <View class="overflow-hidden rounded-(--radius) border border-border bg-card">
            <Each of={a()?.changes ?? []} key={(f) => f.path}>
              {(f, i) => (
                <If
                  when={f().image}
                  else={
                    <Button
                      testID={`file-${f().path}`}
                      onPress={() => nav.push({ name: "diff", id: props.id, path: f().path })}
                      class={`flex-row items-center gap-3 px-4 py-3.5 active:bg-muted ${i() > 0 ? "border-t border-border" : ""}`}
                    >
                      <Icon name="file" size={18} color="muted-foreground" />
                      <View class="flex-1">
                        <PathText path={f().path} />
                      </View>
                      <LineCounts added={f().added} removed={f().removed} />
                      <Icon name="chevron-right" size={16} color="muted-foreground" />
                    </Button>
                  }
                >
                  {(img) => (
                    <Button
                      testID={`file-${f().path}`}
                      onPress={() => openChange(props.id, f().path)}
                      class={`flex-row items-center gap-3 px-4 py-2.5 active:bg-muted ${i() > 0 ? "border-t border-border" : ""}`}
                    >
                      <Thumb
                        image={imagesOf(a()!).find((x) => x.path === f().path)!}
                        size={48}
                        onPress={() => openChange(props.id, f().path)}
                        testID={`thumb-${f().path}`}
                      />
                      <View class="flex-1 gap-0.5">
                        <PathText path={f().path} />
                        <Text class="text-xs text-muted-foreground">{img().before ? t().misc.changesImgChanged : t().misc.changesImgNew}</Text>
                      </View>
                      <Icon name="chevron-right" size={16} color="muted-foreground" />
                    </Button>
                  )}
                </If>
              )}
            </Each>
          </View>
          <If when={(a()?.changes.length ?? 0) === 0}>
            <Text class="p-6 text-center text-sm text-muted-foreground">{t().misc.changesNone}</Text>
          </If>
        </Scroll>
      </View>
    </NavPage>
  );
}

/** diff:行号(改前 / 改后两列,都是文件里的真实行号)+ 符号固定在左边,正文一列横向滚动。正文不折行(折行会丢缩进、
 *  长 token 首行空着),每行等高,两列对得上。块头写成「第 40 行附近」;删除行浅红底、新增行浅绿底(和终端一致)。 */
export function DiffLines(props: { lines: string[] }) {
  const rows = () => {
    let oldN = 0;
    let newN = 0;
    return props.lines.map((line) => {
      const kind = line[0];
      if (kind === "@") {
        const m = /(\d+)(?:,\d+)? \+(\d+)/.exec(line);
        oldN = m ? Number(m[1]) : 0;
        newN = m ? Number(m[2]) : 0;
        // 「@ 84,9 +84,14 @@ impl Relay {」→「第 84 行附近 · impl Relay {」
        const ctx = line.split("@@")[1]?.trim() ?? "";
        const at = Math.max(1, newN);
        return { kind, text: `${t().misc.diffNear(at)}${ctx ? ` · ${ctx}` : ""}`, old: "", now: "" };
      }
      const text = line.slice(2);
      if (kind === "+") return { kind, text, old: "", now: String(newN++) };
      if (kind === "-") return { kind, text, old: String(oldN++), now: "" };
      return { kind: " ", text, old: String(oldN++), now: String(newN++) };
    });
  };
  const bg = (k: string) => (k === "@" ? "bg-muted" : k === "+" ? "bg-ok/10" : k === "-" ? "bg-danger/10" : "");
  return (
    <View testID="diff-lines" class="flex-row overflow-hidden rounded-(--radius) border border-border bg-card">
      <View class="border-r border-border">
        <Each of={rows()}>
          {(r) => (
            <View class={`h-6 flex-row items-center pr-1 ${bg(r().kind)}`}>
              <Text class="w-8 text-right font-mono text-[11px] text-muted-foreground opacity-70">{r().old}</Text>
              <Text class="w-8 text-right font-mono text-[11px] text-muted-foreground opacity-70">{r().now}</Text>
              <Text class={`w-4 text-center font-mono text-xs ${r().kind === "+" ? "text-ok" : r().kind === "-" ? "text-danger" : "text-muted-foreground"}`}>
                {r().kind === "+" ? "+" : r().kind === "-" ? "−" : ""}
              </Text>
            </View>
          )}
        </Each>
      </View>
      <Scroll horizontal class="flex-1" contentClass="min-w-full flex-col items-stretch" scrollbar={false}>
        <Each of={rows()}>
          {(r) => (
            <View class={`h-6 justify-center pl-2 pr-4 ${bg(r().kind)}`}>
              <Text class={`${r().kind === "@" ? "text-xs text-muted-foreground" : "font-mono text-xs text-foreground"}`}>{r().text || " "}</Text>
            </View>
          )}
        </Each>
      </Scroll>
    </View>
  );
}

export function DiffPage(props: { id: string; path: string }) {
  const f = () => agentById(props.id)?.changes.find((c) => c.path === props.path);
  const name = () => props.path.split("/").pop() ?? props.path;
  return (
    <NavPage title={name()} headerVisible={false}>
      <View class="flex-1 bg-background">
        <PageHeader back title={name()} subtitle={`${agentById(props.id)?.worktree} · ${props.path}`} />
        <Scroll class="flex-1" contentClass="gap-3 p-3 pb-[calc(env(safe-area-inset-bottom)+16px)]">
          <If when={f()} else={<Text class="p-6 text-center text-sm text-muted-foreground">{t().misc.diffNoChange}</Text>}>
            {(file) => (
              <View class="gap-3">
                <View class="flex-row items-center justify-between px-1">
                  <Text class="text-xs text-muted-foreground">{t().misc.diffReadOnly}</Text>
                  <LineCounts added={file().added} removed={file().removed} />
                </View>
                <DiffLines lines={file().diff} />
              </View>
            )}
          </If>
        </Scroll>
      </View>
    </NavPage>
  );
}
