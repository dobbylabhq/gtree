// gtree 推送转发服务(Cloudflare Worker)。说明、协议、自建步骤见 README.md 和 docs/mobile-push-plan.md。
// 无状态:不用 KV / D1 / Durable Object;限流计数和 JWT 缓存在实例内存里。

import { JwtCache } from "./jwt.ts";
import { createHandler, type Env } from "./handler.ts";
import { MemoryLimiter } from "./ratelimit.ts";

const handle = createHandler({
  now: () => Math.floor(Date.now() / 1000),
  fetch: (url, init) => fetch(url, init),
  limiter: new MemoryLimiter(),
  jwt: new JwtCache(),
});

export default {
  fetch(req: Request, env: Env): Promise<Response> {
    return handle(req, env);
  },
};
