// Runs the relay on this computer with a stand-in browser and the official MCP client.
import { spawn } from 'node:child_process';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { UnauthorizedError } from '@modelcontextprotocol/sdk/client/auth.js';

const KEY = 'a1'.repeat(32), PORT = 8791, BASE = `http://localhost:${PORT}`;
const state = mkdtempSync(join(tmpdir(), 'relay-'));
const dev = spawn('node_modules/.bin/wrangler', ['dev', '--port', String(PORT), '--var', `DEVICE_KEY:${KEY}`, '--persist-to', state], { detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
let log = '';
dev.stdout.on('data', (d) => (log += d)); dev.stderr.on('data', (d) => (log += d));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const { WebSocket } = await import('undici').catch(() => globalThis);
function device(id, name, code) {
  return new Promise((ready, fail) => {
    const s = new WebSocket(`${BASE.replace('http', 'ws')}/device`, { headers: { Authorization: `Bearer ${KEY}` } });
    s.addEventListener('open', () => {
      const schema = { type: 'object', properties: { tab: { type: 'integer' } }, required: [] };
      s.send(JSON.stringify({ hello: { id, name, rules: '規則', tools: [{ name: 'browser_read', description: '読む', inputSchema: schema }, { name: 'browser_look', description: '見る', inputSchema: schema }] } }));
      setTimeout(() => ready(s), 200);
    });
    s.addEventListener('error', fail);
    s.calls = [];
    s.addEventListener('message', async ({ data }) => {
      if (data === 'pong') { s.pong = true; return; }
      const m = JSON.parse(data);
      if (m.login) return s.send(JSON.stringify({ done: m.login, ok: m.code === code }));
      s.calls.push(m);
      if (s.slow) return;
      if (m.args.wait) await sleep(m.args.wait);
      s.send(JSON.stringify(m.tool === 'browser_look' ? { done: m.call, picture: 'QUJD' } : { done: m.call, text: `${name}のページ` }));
    });
  });
}

/** What the AI app keeps about its login. */
function app() {
  return {
    redirectUrl: 'https://claude.example/callback',
    clientMetadata: { client_name: '試験<b>', redirect_uris: ['https://claude.example/callback'], grant_types: ['authorization_code', 'refresh_token'], response_types: ['code'], token_endpoint_auth_method: 'none' },
    clientInformation() { return this.info; }, saveClientInformation(i) { this.info = i; },
    tokens() { return this.kept; }, saveTokens(t) { this.kept = t; },
    redirectToAuthorization(u) { this.at = u; },
    saveCodeVerifier(v) { this.verifier = v; }, codeVerifier() { return this.verifier; },
    invalidateCredentials() { this.kept = undefined; },
  };
}
const connect = async (auth) => {
  const client = new Client({ name: 'test', version: '1' });
  const transport = new StreamableHTTPClientTransport(new URL(`${BASE}/mcp`), { authProvider: auth });
  try { await client.connect(transport); return { client }; }
  catch (e) { if (!(e instanceof UnauthorizedError)) throw e; return { transport }; }
};
async function login(auth, code, answer = 'yes') {
  const { transport } = await connect(auth);
  assert(transport, 'must ask for a login');
  const shown = await fetch(auth.at, { redirect: 'manual' });
  const html = await shown.text();
  assert.equal(shown.status, 200, html);
  assert(html.includes('claude.example') && !html.includes('試験<b>'), 'shows who asks, safely');
  const cookie = shown.headers.getSetCookie().map((c) => c.split(';')[0]).join('; ');
  const handle = html.match(/name="handle" value="([^"]+)"/)[1].replace(/&#(\d+);/g, (_, n) => String.fromCharCode(n));
  const done = await fetch(auth.at, { method: 'POST', redirect: 'manual', headers: { cookie, origin: BASE }, body: new URLSearchParams({ handle, code, answer }) });
  if (done.status !== 302) return done.status;
  const to = new URL(done.headers.get('location'));
  if (to.searchParams.has('error')) return to.searchParams.get('error');
  await transport.finishAuth(to.searchParams.get('code'));
  return 'in';
}

try {
  for (let i = 0; ; i++) { if (await fetch(BASE).then((r) => r.ok, () => false)) break; assert(i < 120, log); await sleep(250); }
  assert.equal((await fetch(`${BASE}/mcp`, { method: 'POST' })).status, 401);
  const front = await (await fetch(BASE)).text();
  assert.match(front, /鍵: 入っています/);
  assert.ok(!front.includes(KEY));
  assert.equal((await fetch(`${BASE}/device`, { headers: { Authorization: 'Bearer no' } })).status, 401);

  const nobody = app();
  assert.equal(await login(nobody, '12345678'), 403, 'no browser, no login');
  const pc = await device('aa', '居間のPC', '12345678');
  assert.equal(await login(app(), '00000000'), 403, 'wrong number');
  assert.equal(await login(app(), '12345678', 'no'), 'access_denied');
  const auth = app();
  assert.equal(await login(auth, '12345678'), 'in');

  const { client } = await connect(auth);
  assert.equal(client.getInstructions(), '規則');
  const { tools } = await client.listTools();
  assert.equal(tools.length, 2);
  assert(tools[0].inputSchema.properties.device.description.includes('居間のPC'));
  const read = async (args = {}, name = 'browser_read') => (await client.callTool({ name, arguments: args })).content[0];
  assert.equal((await read({ tab: 1 })).text, '居間のPCのページ');
  assert.deepEqual(pc.calls[0].args, { tab: 1 });
  assert.equal(pc.calls[0].who, '試験<b>');
  assert.equal((await read({}, 'browser_look')).data, 'QUJD');
  assert.equal(pc.calls[1].session, pc.calls[0].session);
  // Another request of the same app is the same conversation.
  const again = await connect(auth);
  await again.client.callTool({ name: 'browser_read', arguments: {} });
  assert.equal(pc.calls[2].session, pc.calls[0].session);

  // Longer than a beat of the stream, as when the owner is asked something.
  assert.equal((await read({ wait: 16_000 })).text, '居間のPCのページ');

  const phone = await device('bb', 'スマホ', 'x');
  assert((await read()).text.includes('device'), 'asks which one');
  assert.equal((await read({ device: 'bb' })).text, 'スマホのページ');
  assert(!('device' in phone.calls[0].args));
  pc.send('ping'); await sleep(300); assert(pc.pong);
  // The line breaks while something is under way.
  phone.slow = true;
  const broken = read({ device: 'bb' });
  await sleep(300); phone.close();
  assert((await broken).text.includes('切れました'));

  // Revoked: neither the token nor its renewal works.
  pc.send(JSON.stringify({ revoke: true })); await sleep(700);
  assert((await connect(auth)).transport, 'has to log in again');
  pc.close();
  console.log('ok');
} finally {
  process.kill(-dev.pid);
  rmSync(state, { recursive: true, force: true });
}
process.exit(0);
