// The transcript cases: runs each case through the genuine TS Agent SDK's functions that read transcripts without
// Claude Code, and writes what came out. scripts/sdk-parity makes the files and reads the answers.
// Usage: node transcripts.mjs <transcripts-run.json>
import { createReadStream, createWriteStream, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const run = JSON.parse(readFileSync(process.argv[2], 'utf8'));
if (run.now) {
  const now = Date.parse(run.now);
  const Real = Date;
  globalThis.Date = class extends Real {
    constructor(...args) {
      super(...(args.length === 0 ? [now] : args));
    }
    static now() {
      return now;
    }
  };
}
const sdk = await import(pathToFileURL(run.sdk).href);

const calls = {
  copyTranscriptForFork: (c) => sdk.copyTranscriptForFork(createReadStream(c.source), createWriteStream(c.output), c.options),
  copySubagentsForFork: async (c, answer) => {
    await sdk.copySubagentsForFork({
      ...c.options,
      createFile: async (folder, name, content) => {
        if (c.refuse?.includes(name)) throw Object.assign(new Error('refused'), { code: 'EACCES' });
        const file = { folder, name, content: Buffer.from(content).toString('base64') };
        answer.created.push(file);
        if (c.lose?.includes(name)) return;
        mkdirSync(folder, { recursive: true });
        writeFileSync(join(folder, name), content);
      },
      warn: (message) => answer.warnings.push(message),
    });
    for (const file of answer.created) file.time = statSync(join(file.folder, file.name), { throwIfNoEntry: false })?.mtime.toISOString();
  },
  readUsageStats: (c) => sdk.readUsageStats(c.options),
};

const answers = [];
for (const c of run.cases) {
  const answer = { created: [], warnings: [] };
  try {
    answer.result = await calls[c.call](c, answer);
  } catch (err) {
    answer.error = { name: err?.name ?? typeof err };
  }
  answers.push(answer);
}
writeFileSync(run.out, JSON.stringify(answers) + '\n');
