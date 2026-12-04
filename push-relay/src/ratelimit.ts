// 限流。Worker 不存东西(不用 KV / D1 / Durable Object),计数放在每个实例的内存里:不精确(多个实例各数各的、
// 实例回收就清零),但挡得住单个来源的猛刷。配了 Workers 的 Rate Limiting 绑定(RL_REGISTER / RL_PUSH)时再叠一层
// 「每分钟」的突发限制(绑定只支持 10 / 60 秒的窗口,免费计划能不能用官方没写,所以是可选的)。

export interface RateLimitBinding {
  limit(opts: { key: string }): Promise<{ success: boolean }>;
}

interface Slot {
  n: number;
  reset: number;
}

export class MemoryLimiter {
  private m = new Map<string, Slot>();
  private max: number;

  constructor(maxKeys = 20_000) {
    this.max = maxKeys;
  }

  private slot(key: string, window: number, now: number): Slot {
    let s = this.m.get(key);
    if (!s || s.reset <= now) {
      if (!s) this.evict(now);
      s = { n: 0, reset: now + window };
      this.m.set(key, s);
    }
    return s;
  }

  /** 这几个窗口都还有余量才算放行,放行时每个都记一次;有一个满了就都不记。 */
  take(now: number, rules: { key: string; limit: number; window: number }[]): boolean {
    const slots = rules.map((r) => [this.slot(r.key, r.window, now), r.limit] as const);
    if (slots.some(([s, limit]) => s.n >= limit)) return false;
    for (const [s] of slots) s.n++;
    return true;
  }

  /** 只看不记 */
  ok(now: number, key: string, limit: number): boolean {
    const s = this.m.get(key);
    return !s || s.reset <= now || s.n < limit;
  }

  /** 只记不看(记失败次数用) */
  add(now: number, key: string, window: number): void {
    this.slot(key, window, now).n++;
  }

  size(): number {
    return this.m.size;
  }

  private evict(now: number): void {
    if (this.m.size < this.max) return;
    for (const [k, s] of this.m) if (s.reset <= now) this.m.delete(k);
    if (this.m.size < this.max) return;
    // 还是满:丢最早放进来的一半(Map 按插入顺序迭代)。只有大量不同来源同时刷才会走到这
    let drop = Math.ceil(this.m.size / 2);
    for (const k of this.m.keys()) {
      if (drop-- <= 0) break;
      this.m.delete(k);
    }
  }
}

export const LIMITS = {
  /** 注册:每个 IP 每小时 10 次 */
  registerPerIpHour: 10,
  /** 推送:每张票每小时 60 条、每天 300 条 */
  pushPerTicketHour: 60,
  pushPerTicketDay: 300,
  /** 推送请求验不过(坏票 / 签名不对 / 格式错)的:每个 IP 每小时 30 次,超了直接 429,不再解票验签 */
  badPushPerIpHour: 30,
} as const;
