// 终端页按需加载(mobile.md 1c「首屏体积」):终端页连同它内嵌的 xterm 网页和字体(ui/terminal/page.gen.ts,约 1.3MB)
// 不打进首屏。网页版 `nsh package --target web` 把 `import()` 拆成单独的文件,用到时才下载;App(原生包)里 import() 当场就好,
// 没有差别。可能马上要用的地方(进对话页、卡片上有「去终端里回答」)先在后台取一下,点的时候就是现成的。
import { signal, Text, View } from "nsh";
import { NavPage } from "nsh/base";
import { t } from "../i18n";
import { agentById } from "../store";
import { PageHeader } from "../ui/kit";

type TerminalModule = typeof import("./Terminal");

let mod: TerminalModule | undefined;
let loading: Promise<TerminalModule> | undefined;
const ready = signal(false);
const failed = signal(false);

/** 取终端页的代码(只取一次;失败了下次再取)。 */
export function preloadTerminal(): Promise<TerminalModule> {
  return (loading ??= import("./Terminal").then(
    (m) => {
      mod = m;
      failed.set(false);
      ready.set(true);
      return m;
    },
    (e) => {
      loading = undefined;
      failed.set(true);
      throw e;
    },
  ));
}

function Loaded(props: { id: string }) {
  const Page = mod!.TerminalPage;
  return <Page id={props.id} />;
}

/** 导航栈里的终端页:代码到了画真的,没到先画一个同样底色、带返回的空页(不闪白)。 */
export function LazyTerminalPage(props: { id: string }) {
  void preloadTerminal().catch(() => {});
  return (
    <If
      when={ready()}
      else={
        <NavPage title="" headerVisible={false}>
          <View class="flex-1 bg-term">
            <PageHeader back title={agentById(props.id)?.worktree ?? t().term.title} subtitle={agentById(props.id)?.project} />
            <View class="flex-1 items-center justify-center px-10">
              <Text testID="term-loading" class="text-center text-sm leading-6 text-muted-foreground">
                {failed() ? t().term.loadFailed : ""}
              </Text>
            </View>
          </View>
        </NavPage>
      }
    >
      <Loaded id={props.id} />
    </If>
  );
}
