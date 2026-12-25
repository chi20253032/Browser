// Cloudflare's dashboard has two places for variables, and the one for builds is easily taken for the other.
// A key put there is only seen while building, so it is handed on to the Worker here. The file is never committed.
import { writeFileSync } from 'node:fs';
const key = (process.env.DEVICE_KEY ?? '').trim();
const good = /^[0-9a-f]{64}$/.test(key);
writeFileSync(new URL('src/key.gen.ts', import.meta.url), `export const BUILT = '${good ? key : ''}';\n`);
console.log(`DEVICE_KEY among the build variables: ${good ? 'yes' : key ? 'not a key' : 'no'}`);
