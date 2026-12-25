// Joins AI apps, which can only reach servers on the internet, to the owner's own browsers, which call in from home.
// Runs in the owner's account. Nothing that passes through is stored.
import { BUILT } from './key.gen';
import { OAuthProvider, AuthorizationError, CimdFetchError, getOAuthApi, type OAuthHelpers, type OAuthProviderOptions } from '@cloudflare/workers-oauth-provider';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { WebStandardStreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/webStandardStreamableHttp.js';
import { CallToolRequestSchema, ListToolsRequestSchema, type CallToolResult } from '@modelcontextprotocol/sdk/types.js';
import { DurableObject } from 'cloudflare:workers';

export interface Env {
  OAUTH_KV: KVNamespace;
  HOME: DurableObjectNamespace<Home>;
  DEVICE_KEY?: string;
  OAUTH_PROVIDER: OAuthHelpers;
}

/** What a login leads to. */
type Props = { grant: string; client: string; epoch: number };
type Device = { id: string; name: string };
type Tool = { name: string; description: string; inputSchema: { type: 'object'; properties: Record<string, object>; required: string[] } };
type Hello = Device & { rules: string; tools: Tool[] };
type Answer = { text?: string; picture?: string; error?: string; ok?: boolean };

const OWNER = 'owner';
const SCOPE = 'browser';
const home = (env: Env) => env.HOME.get(env.HOME.idFromName('home'));

async function same(a: string, b: string): Promise<boolean> {
  const digest = (t: string) => crypto.subtle.digest('SHA-256', new TextEncoder().encode(t));
  const [x, y] = await Promise.all([digest(a), digest(b)]);
  return crypto.subtle.timingSafeEqual(x, y);
}

/** Holds the lines to the owner's browsers. There is one. */
export class Home extends DurableObject<Env> {
  private last = 0;
  private waiting = new Map<number, { from: WebSocket; done: (a: Answer) => void }>();

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    // Keeps the line alive without waking this program.
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair('ping', 'pong'));
  }

  override async fetch(): Promise<Response> {
    if (this.ctx.getWebSockets().length >= 16) return new Response('too many devices', { status: 429 });
    const { 0: theirs, 1: ours } = new WebSocketPair();
    this.ctx.acceptWebSocket(ours);
    return new Response(null, { status: 101, webSocket: theirs });
  }

  private lines(): { device: Device; socket: WebSocket }[] {
    return this.ctx.getWebSockets().flatMap((socket) => {
      const device = socket.deserializeAttachment() as Device | null;
      return device && socket.readyState === WebSocket.READY_STATE_OPEN ? [{ device, socket }] : [];
    });
  }

  override async webSocketMessage(socket: WebSocket, data: string | ArrayBuffer): Promise<void> {
    if (typeof data !== 'string') return;
    const m = JSON.parse(data) as { hello?: Hello; done?: number; revoke?: boolean } & Answer;
    if (m.hello) {
      const { id, name, rules, tools } = m.hello;
      // The same browser again: its old line is dead.
      for (const old of this.lines()) if (old.device.id === id && old.socket !== socket) old.socket.close(1000, 'replaced');
      socket.serializeAttachment({ id, name: String(name).slice(0, 40) } satisfies Device);
      await this.ctx.storage.put('about', { rules, tools });
    } else if (m.revoke) {
      // At once here; the grants themselves follow.
      await this.ctx.storage.put('epoch', (await this.epoch()) + 1);
      const oauth = getOAuthApi(options('https://relay.invalid'), this.env);
      for (let cursor: string | undefined; ;) {
        const page = await oauth.listUserGrants(OWNER, cursor ? { cursor } : undefined);
        for (const g of page.items) await oauth.revokeGrant(g.id, OWNER);
        if (!page.cursor) break;
        cursor = page.cursor;
      }
    } else if (typeof m.done === 'number') {
      const w = this.waiting.get(m.done);
      if (w?.from === socket) { this.waiting.delete(m.done); w.done(m); }
    }
  }

  override async webSocketClose(socket: WebSocket): Promise<void> {
    for (const [n, w] of this.waiting) {
      if (w.from !== socket) continue;
      this.waiting.delete(n);
      w.done({ error: 'ブラウザとの接続が切れました。操作が済んでいるかもしれないので、続ける前に確かめてください' });
    }
  }
  override async webSocketError(socket: WebSocket): Promise<void> {
    await this.webSocketClose(socket);
  }

  private ask(socket: WebSocket, message: object): Promise<Answer> {
    return new Promise((done) => {
      const n = ++this.last;
      this.waiting.set(n, { from: socket, done });
      try { socket.send(JSON.stringify({ ...message, ...('call' in message ? { call: n } : { login: n }) })); }
      catch { this.waiting.delete(n); done({ error: 'ブラウザにつながっていません' }); }
    });
  }

  async epoch(): Promise<number> {
    return (await this.ctx.storage.get<number>('epoch')) ?? 0;
  }

  async about(): Promise<{ rules: string; tools: Tool[]; devices: Device[] }> {
    const about = (await this.ctx.storage.get<{ rules: string; tools: Tool[] }>('about')) ?? { rules: '', tools: [] };
    return { ...about, devices: this.lines().map((l) => l.device) };
  }

  /** Whether a browser of the owner is showing this number right now. */
  async login(code: string): Promise<boolean> {
    const limit = new Promise<Answer>((done) => setTimeout(() => done({}), 10_000));
    const answers = await Promise.all(this.lines().map((l) => Promise.race([this.ask(l.socket, { code }), limit])));
    return answers.some((a) => a.ok === true);
  }

  async call(props: Props, wanted: string | undefined, tool: string, args: Record<string, any>): Promise<Answer> {
    const lines = this.lines();
    const names = lines.map((l) => `${l.device.name}（${l.device.id}）`).join('、');
    if (!lines.length) return { error: 'Shizukuがつながっていません。PCかスマホでShizukuを開き、「外からClaudeで操作」をオンにしてください' };
    if (!wanted && lines.length > 1) return { error: `device に操作するものを指定してください: ${names}` };
    const line = wanted ? lines.find((l) => l.device.id === wanted) : lines[0];
    if (!line) return { error: `その機器はつながっていません。今つながっているもの: ${names}` };
    // Apps may start a new MCP session for every request, so the login stands for the conversation.
    return this.ask(line.socket, { call: 0, session: props.grant, who: props.client, tool, args });
  }
}

/** Comments keep the answer's stream open while the owner thinks about a question on the screen. */
function patient(response: Response): Response {
  if (!response.body || !response.headers.get('content-type')?.startsWith('text/event-stream')) return response;
  const { readable, writable } = new TransformStream<Uint8Array, Uint8Array>();
  const [reader, writer] = [response.body.getReader(), writable.getWriter()];
  void (async () => {
    const beat = setInterval(() => void writer.write(new TextEncoder().encode(': waiting\n\n')).catch(() => {}), 15_000);
    try {
      for (let r; !(r = await reader.read()).done;) await writer.write(r.value);
      await writer.close();
    } catch (e) {
      await Promise.allSettled([reader.cancel(e), writer.abort(e)]);
    } finally { clearInterval(beat); }
  })();
  return new Response(readable, response);
}

const mcp = {
  async fetch(request: Request, env: Env, ctx: ExecutionContext & { props: Props }): Promise<Response> {
    const { props } = ctx;
    const place = home(env);
    if ((await place.epoch()) !== props.epoch) {
      return new Response(null, { status: 401, headers: { 'WWW-Authenticate': `Bearer error="invalid_token", resource_metadata="${new URL(request.url).origin}/.well-known/oauth-protected-resource/mcp"` } });
    }
    const about = await place.about();
    const list = about.devices.map((d) => `${d.id} = ${d.name}`).join('、') || 'なし';
    const server = new Server({ name: 'shizuku', version: '0.1.0' }, { capabilities: { tools: {} }, instructions: about.rules });
    server.setRequestHandler(ListToolsRequestSchema, () => ({
      tools: about.tools.map((t) => ({
        ...t,
        inputSchema: { ...t.inputSchema, properties: { ...t.inputSchema.properties, device: { type: 'string', description: `操作する機器の番号。1台だけなら不要。タブ番号は機器ごとに別です。今つながっているもの: ${list}` } } },
      })),
    }));
    server.setRequestHandler(CallToolRequestSchema, async ({ params }): Promise<CallToolResult> => {
      const { device, ...args } = params.arguments ?? {};
      const a = await place.call(props, typeof device === 'string' && device ? device : undefined, params.name, args);
      if (a.picture) return { content: [{ type: 'image', data: a.picture, mimeType: 'image/png' }] };
      return a.text === undefined ? { content: [{ type: 'text', text: a.error ?? '失敗しました' }], isError: true } : { content: [{ type: 'text', text: a.text }] };
    });
    const transport = new WebStandardStreamableHTTPServerTransport({ sessionIdGenerator: undefined });
    await server.connect(transport);
    return patient(await transport.handleRequest(request));
  },
};

const escape = (t: string) => t.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const page = (body: string, headers = new Headers(), status = 200) => {
  headers.set('Content-Type', 'text/html; charset=utf-8');
  headers.set('Referrer-Policy', 'no-referrer');
  return new Response(`<!doctype html><html lang="ja"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Shizuku</title>
<style>:root{color-scheme:light dark}body{font:16px/1.7 system-ui;max-width:26rem;margin:12vh auto;padding:0 1.2rem}input,button{font:inherit;padding:.7rem 1rem;border-radius:1rem;border:1px solid #8886;box-sizing:border-box}
input{width:100%;font-size:1.6rem;letter-spacing:.2em;text-align:center}button{margin:.8rem .4rem 0 0}button[value=yes]{background:#1a66d9;color:#fff;border:0}.bad{color:#c62828}</style>${body}</html>`, { status, headers });
};

/** Only someone who sees one of the owner's browsers can log in. */
async function authorize(request: Request, env: Env): Promise<Response> {
  const oauth = env.OAUTH_PROVIDER;
  try {
    if (request.method === 'GET') {
      const wish = await oauth.parseAuthRequest(request);
      const who = await oauth.describeConsent(wish);
      const consent = await oauth.beginConsent(wish);
      return page(`<h1>ブラウザの操作を許可しますか？</h1>
<p>相手: <b>${escape(who.clientName)}</b><br>許可の届け先: <b>${escape(who.redirectHost)}</b>${who.clientDomain ? '' : '（名前は相手が名乗ったもので、確認されていません）'}</p>
${who.redirectIsLoopback ? '<p class="bad">この端末の中のアプリに許可が渡ります。自分で始めた操作でなければ、やめてください。</p>' : ''}
<p>Shizukuの「外からClaudeで操作」→「ログイン番号を出す」に出た番号を入れてください。</p>
<form method="post"><input type="hidden" name="handle" value="${escape(consent.handle)}"><input name="code" inputmode="numeric" autocomplete="off" maxlength="12" autofocus aria-label="ログイン番号">
<button name="answer" value="yes">許可</button><button name="answer" value="no">やめる</button></form>`, consent.headers);
    }
    if (request.method !== 'POST') return new Response(null, { status: 405 });
    const form = await request.formData();
    const handle = String(form.get('handle'));
    if (form.get('answer') !== 'yes') return new Response(null, { status: 302, headers: (await oauth.denyConsent(request, handle)).headers });
    const approved = await oauth.approveConsent(request, handle, { scope: [SCOPE] });
    const place = home(env);
    if (!(await place.login(String(form.get('code')).slice(0, 12)))) {
      return page('<h1 class="bad">番号が違います</h1><p>番号は10分で切れ、1回だけ使えます。Shizukuがつながっているか確かめ、新しい番号を出して、Claudeのアプリで接続をやり直してください。</p>', undefined, 403);
    }
    const props: Props = { grant: crypto.randomUUID(), client: (await oauth.describeConsent(approved.request)).clientName.slice(0, 40), epoch: await place.epoch() };
    const { redirectTo } = await oauth.completeAuthorization({ request: approved.request, userId: OWNER, metadata: {}, scope: [SCOPE], props });
    approved.headers.set('Location', redirectTo);
    return new Response(null, { status: 302, headers: approved.headers });
  } catch (e) {
    if (e instanceof AuthorizationError && e.redirectTo) return Response.redirect(e.redirectTo, 302);
    if (e instanceof AuthorizationError || e instanceof CimdFetchError) return page('<h1 class="bad">接続できません</h1><p>Claudeのアプリで、接続を初めからやり直してください。</p>', undefined, 400);
    throw e;
  }
}

const ownerKey = (env: Env) => env.DEVICE_KEY?.trim() || BUILT;

/** Tells the owner what is wrong with the key, never the key itself. */
function keyState(key: string): string {
  if (!key) return '<p class="bad"><b>鍵がまだ入っていません。</b>Cloudflareのこの中継の「Settings」→「Variables and Secrets」に、DEVICE_KEY という名前で入れてください。</p>';
  if (!/^[0-9a-f]{64}$/.test(key)) return '<p class="bad"><b>DEVICE_KEY に、鍵ではない文字が入っています。</b>Shizukuの「① 中継の鍵をコピー」を押した直後に、貼り直してください。</p>';
  return '<p>鍵: 入っています。Shizukuに「鍵が違います」と出るときは、別の鍵です。「① 中継の鍵をコピー」を押した直後に、貼り直してください。「Build」の中の変数に入れた鍵は、次のデプロイから使われます。</p>';
}

const rest = {
  async fetch(request: Request, env: Env): Promise<Response> {
    const { pathname, origin } = new URL(request.url);
    if (pathname === '/authorize') return authorize(request, env);
    if (pathname === '/device') {
      const key = request.headers.get('Authorization')?.replace(/^Bearer /, '') ?? '';
      const owner = ownerKey(env);
      if (owner.length < 32 || !(await same(key, owner))) return new Response('wrong key', { status: 401 });
      if (request.headers.get('Upgrade') !== 'websocket') return new Response(null, { status: 426 });
      return home(env).fetch(request);
    }
    if (pathname === '/') return page(`<h1>Shizukuの中継</h1>${keyState(ownerKey(env))}<p>Shizukuの「中継のアドレスを入れる」に、このアドレスを入れてください。</p><p><b>${escape(origin)}</b></p><p>Claudeのアプリのカスタムコネクタには、次を入れます。</p><p><b>${escape(origin)}/mcp</b></p>`);
    return new Response(null, { status: 404 });
  },
};

function options(origin: string): OAuthProviderOptions<Env> {
  return {
    apiRoute: '/mcp',
    apiHandler: mcp as never,
    defaultHandler: rest,
    authorizeEndpoint: '/authorize',
    tokenEndpoint: '/token',
    clientRegistrationEndpoint: '/register',
    clientIdMetadataDocumentEnabled: true,
    scopesSupported: [SCOPE],
    requiredScopes: [SCOPE],
    refreshTokenIdleTTL: 30 * 86400,
    // The address is only known once the owner has deployed this.
    resourceMetadata: { resource: `${origin}/mcp`, authorization_servers: [origin], resource_name: 'Shizuku' },
  };
}

export default {
  fetch(request: Request, env: Env, ctx: ExecutionContext): Promise<Response> {
    return new OAuthProvider(options(new URL(request.url).origin)).fetch(request, env, ctx);
  },
} satisfies ExportedHandler<Env>;
