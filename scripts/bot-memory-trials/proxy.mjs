#!/usr/bin/env node
// Forwards a bot's Claude Code requests to the Anthropic API. For a trial chat it sets the date Claude Code states to the chat's data-set date, drops the host's platform and OS lines, and keeps the first request of each chat as the model input it saw.
// node scripts/bot-memory-trials/proxy.mjs <unix socket>
// The model input of each chat goes to model-input/ beside the bot's folder, the model of each request to model-input/requests.jsonl.
import http from 'node:http';
import https from 'node:https';
import fs from 'node:fs';
import path from 'node:path';

const [socket] = process.argv.slice(2);
fs.rmSync(socket, { force: true });

const cwdOf = (text) => /Primary working directory: (\S+)/.exec(text)?.[1] ?? /Working directory: (\S+)/.exec(text)?.[1] ?? null;
const clockOf = (cwd) => { try { return fs.readFileSync(path.join(path.dirname(cwd), 'clock'), 'utf8').trim(); } catch { return null; } };

function rewriteText(text, clock) {
  let out = text.replace(/^.*\b(Platform|OS Version):.*\n?/gmu, '');
  if (clock) out = out.replace(/Today's date is [^\n.]*(\.)?/gu, `Today's date is ${clock}.`);
  return out;
}

function walk(value, fn) {
  if (typeof value === 'string') return fn(value);
  if (Array.isArray(value)) return value.map((v) => walk(v, fn));
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, walk(v, fn)]));
  return value;
}

const seen = new Set();
http.createServer((req, res) => {
  const chunks = [];
  req.on('data', (c) => chunks.push(c));
  req.on('end', () => {
    let body = Buffer.concat(chunks);
    const headers = { ...req.headers, host: 'api.anthropic.com' };
    if (req.method === 'POST' && req.url.startsWith('/v1/messages') && body.length) {
      try {
        const json = JSON.parse(body.toString('utf8'));
        const cwd = cwdOf(JSON.stringify(json.messages ?? []).replace(/\\n/g, '\n'));
        const clock = cwd ? clockOf(cwd) : null;
        const out = { ...json, system: walk(json.system, (s) => rewriteText(s, clock)), messages: walk(json.messages, (s) => rewriteText(s, clock)) };
        body = Buffer.from(JSON.stringify(out));
        delete headers['content-length'];
        headers['content-length'] = String(body.length);
        const logDir = cwd ? path.join(path.dirname(cwd), 'model-input') : null;
        if (logDir) {
          fs.mkdirSync(logDir, { recursive: true });
          fs.appendFileSync(path.join(logDir, 'requests.jsonl'), JSON.stringify({ at: new Date().toISOString(), model: out.model, clock, tools: (out.tools ?? []).length }) + '\n');
        }
        if (logDir && Array.isArray(out.tools) && out.tools.length) {
          const first = JSON.stringify(out.messages?.find((m) => m.role === 'user') ?? '').slice(-4000);
          const key = cwd + '|' + first;
          if (!seen.has(key)) {
            seen.add(key);
            fs.writeFileSync(path.join(logDir, Date.now() + '.json'), JSON.stringify({ at: new Date().toISOString(), url: req.url, clock, model: out.model, system: out.system, tools: out.tools.map((t) => t.name ?? t.type), messages: out.messages }, null, 2));
          }
        }
      } catch (e) {
        console.error(new Date().toISOString(), 'cannot rewrite request', req.url, e);
        res.writeHead(500);
        res.end('botmem proxy: cannot rewrite request: ' + e.message);
        return;
      }
    }
    const up = https.request({ host: 'api.anthropic.com', port: 443, method: req.method, path: req.url, headers }, (r) => {
      res.writeHead(r.statusCode, r.headers);
      r.pipe(res);
    });
    up.on('error', (e) => { res.writeHead(502); res.end(String(e)); });
    up.end(body);
  });
}).listen(socket, () => console.log('proxy on', socket));
