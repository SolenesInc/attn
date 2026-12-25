#!/usr/bin/env node
import { execFileSync, spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const usage = `usage:
  scripts/rust-train.mjs build <commit> --out <path>
      Build the Rust attnd of <commit> on the runner, for Linux amd64, and copy it to <path>.
  scripts/rust-train.mjs clippy <commit>
      Run make check-rust, the landing gate's format check and clippy of rust/, on <commit> there.
  scripts/rust-train.mjs compare <commit>
      Run scripts/enginecompare-made-up.sh, the Rust daemon beside the Go one, on <commit> there.
  scripts/rust-train.mjs test <commit> [--count N] --all|<test>...
      Build <commit> on the runner and run those tests of scripts/rust-target-tests there.
      A <test> is a name, such as TestX, or "<package> <name> [go-daemon]" as the list has it.
  scripts/rust-train.mjs judge start --seed <seed> [--as <session>] [--tell <session>]
      Judge each new tip of rust-daemon-train by the whole list, in a systemd user service.
  scripts/rust-train.mjs judge stop|status

<commit> can be . for the worktree as it is, with what is not committed and new files.
attnd is built in debug: a release compile of it does not fit the runner. --first puts a job ahead of the
others, which go ahead of the judge and of test --all. Jobs go on beside a landing, held to half of the runner.

The runner is the ssh target of git config attn.rustStore.`;

const script = fs.realpathSync(process.argv[1]);
const guestScript = path.join(path.dirname(script), 'rust-train-guest.sh');
const stateDir = path.join(os.homedir(), '.local/state/rust-train-judge');
const serviceName = 'rust-train-judge';
const runnerSource = 'rust-train-judge/source';
const branch = 'origin/rust-daemon-train';
const pollMs = 60_000;
const repeats = 5;
// 2,127 listed tests encode to 229 KB, and Linux caps one ssh argument at 131,072 bytes.
const testsPerRun = 400;
const keptOutput = 200_000;
const messageChars = 30_000;

const sh = (command, args, options = {}) =>
  execFileSync(command, args, { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['pipe', 'pipe', 'pipe'], ...options }).trim();
const quote = (value) => `'${String(value).replaceAll("'", `'\\''`)}'`;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const short = (commit) => commit.slice(0, 10);

function configuredTarget() {
  try {
    return sh('git', ['config', '--get', 'attn.rustStore']).split(':')[0];
  } catch {
    throw new Error('set git config attn.rustStore <ssh target>:rust-train-judge/cache/attn/rust-builds');
  }
}

function runner(target) {
  const sshOptions = ['-o', 'BatchMode=yes', '-o', 'ConnectTimeout=10', '-o', 'ServerAliveInterval=15'];
  const ssh = (command) => sh('ssh', [...sshOptions, target, command]);
  const git = (...args) => ssh(`git -C ${runnerSource} ${args.map(quote).join(' ')}`);
  const ensureSource = () =>
    ssh(`[ -d ${runnerSource}/.git ] || git clone -q https://github.com/SolenesInc/attn ${runnerSource}`);

  function guest(args, log) {
    const program = Buffer.from(fs.readFileSync(guestScript)).toString('base64');
    const command = `exec bash -c "$(echo ${program} | base64 -d)" rust-train-guest ${args.map(quote).join(' ')}`;
    const child = spawn('ssh', [...sshOptions, target, command], { stdio: ['pipe', 'pipe', 'pipe'] });
    let output = '';
    for (const stream of [child.stdout, child.stderr]) {
      stream.setEncoding('utf8');
      stream.on('data', (chunk) => {
        output += chunk;
        log?.(chunk);
      });
    }
    return new Promise((resolve) => child.on('close', (status) => resolve({ status, output })));
  }

  return { target, ssh, git, ensureSource, guest };
}

function parseList(text) {
  return text
    .split('\n')
    .filter((line) => line && !line.startsWith('#'))
    .map((line) => line.split(/\s+/))
    .filter(([, name]) => name)
    .map(([pkg, name, mark = '']) => ({ pkg, name, mark }));
}

const key = ({ pkg, name, mark }) => [pkg, name, mark].filter(Boolean).join(' ');
const encodeList = (tests) =>
  Buffer.from(tests.map(({ pkg, name, mark }) => `${pkg} ${name} ${mark}\n`).join('')).toString('base64');

function commitOf(revision) {
  if (revision !== '.') return sh('git', ['rev-parse', '--verify', `${revision}^{commit}`]);
  const cwd = sh('git', ['rev-parse', '--show-toplevel']);
  const index = path.join(os.tmpdir(), `rust-train-index-${process.pid}`);
  const env = { ...process.env, GIT_INDEX_FILE: index };
  try {
    fs.copyFileSync(path.resolve(cwd, sh('git', ['rev-parse', '--git-path', 'index'], { cwd })), index);
    const untracked = sh('git', ['ls-files', '--others', '--exclude-standard'], { cwd });
    if (untracked) console.error(`rust-train: new files go along:\n${untracked}`);
    sh('git', ['add', '-A'], { cwd, env });
    return sh('git', ['commit-tree', sh('git', ['write-tree'], { cwd, env }), '-p', 'HEAD', '-m', 'Uncommitted worktree'], { cwd });
  } finally {
    fs.rmSync(index, { force: true });
  }
}

function sendToRunner(revision) {
  const commit = commitOf(revision);
  const remote = runner(configuredTarget());
  remote.ensureSource();
  try {
    sh('git', ['push', '--quiet', '--no-verify', `${remote.target}:${runnerSource}`, `+${commit}:refs/tries/${commit}`]);
  } catch (refused) {
    try {
      remote.git('cat-file', '-e', `refs/tries/${commit}`);
    } catch {
      throw refused;
    }
  }
  return { commit, remote };
}

function laneOfCaller() {
  const checkout = path.basename(sh('git', ['rev-parse', '--show-toplevel']));
  return `${os.hostname()}-${checkout}`.replace(/[^\w.-]/g, '-');
}

const jobOf = ({ first }, { all = false } = {}) => [first ? 'first' : all ? 'judge' : 'later', laneOfCaller()];

async function buildCommand(flags, [revision, flag, out]) {
  if (!revision || flag !== '--out' || !out) throw new Error(usage);
  const { commit, remote } = sendToRunner(revision);
  const { status, output } = await remote.guest([...jobOf(flags), 'attnd', commit], (chunk) => process.stderr.write(chunk));
  const built = output.match(/^rust-train-attnd (\S+)$/m)?.[1];
  if (status !== 0 || !built) throw new Error(`the build of ${short(commit)} failed`);
  fs.mkdirSync(path.dirname(path.resolve(out)), { recursive: true });
  sh('scp', ['-q', '-o', 'BatchMode=yes', `${remote.target}:${built}`, out]);
  console.log(`rust-train: attnd of ${short(commit)} is at ${path.resolve(out)}`);
}

async function checkCommand(flags, step, [revision]) {
  if (!revision) throw new Error(usage);
  const { commit, remote } = sendToRunner(revision);
  const { status } = await remote.guest([...jobOf(flags), step, commit], (chunk) => process.stdout.write(chunk));
  process.exitCode = status ?? 1;
}

async function testCommand(flags, argv) {
  const [revision, ...rest] = argv;
  let count = '';
  const wanted = [];
  for (let i = 0; i < rest.length; i += 1) {
    if (rest[i] === '--count') count = rest[(i += 1)];
    else wanted.push(rest[i]);
  }
  if (!revision || !wanted.length) throw new Error(usage);
  const all = wanted[0] === '--all';
  const commit = commitOf(revision);
  const listed = parseList(sh('git', ['show', `${commit}:scripts/rust-target-tests`]));
  const tests = (all ? [] : wanted).flatMap((spec) => {
    const [first, name, mark = ''] = spec.split(/\s+/);
    if (name) return [{ pkg: first, name, mark }];
    const entries = listed.filter((entry) => entry.name === first);
    if (entries.length) return entries;
    let files;
    try {
      files = sh('git', ['grep', '-lE', `^func ${first}\\(`, commit, '--', '*_test.go']);
    } catch {
      throw new Error(`no test named ${first} at ${short(commit)}`);
    }
    return files.split('\n').map((file) => ({ pkg: `./${path.dirname(file.slice(file.indexOf(':') + 1))}`, name: first, mark: '' }));
  });

  const { remote } = sendToRunner(commit);
  console.log(`rust-train: ${all ? 'all' : tests.length} tests of ${short(commit)} on ${remote.target}`);
  const receipts = `try-${short(commit)}-${process.pid}`;
  const args = [...jobOf(flags, { all }), 'test', commit, receipts, all ? '-' : encodeList(tests), ...(count ? ['-count', count] : [])];
  const { status } = await remote.guest(args, (chunk) => process.stdout.write(chunk));
  process.exitCode = status ?? 1;
}

function judge({ target, seed, as, tell }) {
  const remote = runner(target);
  const statePath = path.join(stateDir, 'state.json');
  const state = fs.existsSync(statePath)
    ? JSON.parse(fs.readFileSync(statePath, 'utf8'))
    : { judged: '', red: {}, flaky: {}, checks: {}, history: [] };
  const save = () => fs.writeFileSync(statePath, JSON.stringify(state, null, 2));
  const log = (line) => console.log(`${new Date().toISOString()} ${line}`);
  const listAt = (commit) => parseList(remote.git('show', `${commit}:scripts/rust-target-tests`));
  const describe = (commit) => {
    const [subject, sessions, seeds] = remote
      .git('log', '-1', '--format=%s%x00%(trailers:key=Attn-Session,valueonly,separator=%x2C)%x00%(trailers:key=Attn-Seed,valueonly,separator=%x2C)', commit)
      .split('\0');
    return { commit, subject, session: sessions?.split(',')[0]?.trim(), seed: seeds?.split(',')[0]?.trim() };
  };

  async function once(id, run) {
    state.pending.done[id] ??= await run();
    save();
    return state.pending.done[id];
  }

  async function step(name, args) {
    const file = path.join(stateDir, 'logs', `${name}.log`);
    fs.writeFileSync(file, '');
    const { status, output } = await remote.guest(['judge', 'judge', ...args], (chunk) => fs.appendFileSync(file, chunk));
    if (status === 255 || status === null) throw new Error(`no verdict from ${target} on ${name}:\n${output.slice(-2000)}`);
    return { status, output: output.slice(-keptOutput) };
  }

  function receipts(run) {
    const outcomes = {};
    for (const [report, mark] of [['rust-daemon', ''], ['go-daemon', 'go-daemon']]) {
      const batches = remote.ssh(
        `for f in rust-train-judge/receipts/${run}/${report}-*.json; do if [ -e "$f" ]; then tr -d '\\n' <"$f"; echo; fi; done`,
      );
      for (const result of batches.split('\n').filter(Boolean).flatMap((batch) => JSON.parse(batch).results ?? [])) {
        if (result.case) continue;
        const [, pkg, name] = result.unit.split(' ');
        if (!name) continue;
        const id = key({ pkg, name, mark });
        const seen = (outcomes[id] ??= { passed: 0, failed: 0 });
        if (result.outcome === 'pass' || result.outcome === 'skip' || result.outcome === 'expected_failure') seen.passed += 1;
        else seen.failed += 1;
      }
    }
    return outcomes;
  }

  function runTests(commit, tests, label, count) {
    const list = encodeList(tests);
    const run = `${label}-${short(commit)}-${createHash('sha256').update(list).digest('hex').slice(0, 8)}`;
    return once(run, async () => {
      const { output } = await step(run, ['test', commit, run, list, ...(count ? ['-count', String(count)] : []), '-v']);
      return { outcomes: receipts(run), output };
    });
  }

  async function inRuns(commit, tests, label, count) {
    const outcomes = {};
    const outputs = [];
    for (let from = 0; from < tests.length; from += testsPerRun) {
      const run = await runTests(commit, tests.slice(from, from + testsPerRun), label, count);
      Object.assign(outcomes, run.outcomes);
      outputs.push(run.output);
    }
    return { outcomes, output: outputs.join('\n') };
  }

  async function redAt(commit, tests, label) {
    const listed = new Set(listAt(commit).map(key));
    const present = tests.filter((test) => listed.has(key(test)));
    if (!present.length) return { red: new Map(), output: '' };
    const { outcomes, output } = await inRuns(commit, present, label, repeats);
    const red = new Map();
    for (const test of present) {
      const seen = outcomes[key(test)];
      if (!seen) red.set(key(test), `reported no result in ${repeats} runs`);
      else if (seen.failed) red.set(key(test), `failed ${seen.failed} of ${seen.failed + seen.passed}`);
    }
    return { red, output };
  }

  async function firstRed(tests, commits, label) {
    if (!tests.length) return [];
    if (commits.length === 2) return [{ commit: commits[1], tests }];
    const middle = Math.floor((commits.length - 1) / 2);
    const { red } = await redAt(commits[middle], tests, label);
    return [
      ...(await firstRed(tests.filter((test) => red.has(key(test))), commits.slice(0, middle + 1), label)),
      ...(await firstRed(tests.filter((test) => !red.has(key(test))), commits.slice(middle), label)),
    ];
  }

  function excerpt(output, name) {
    const lines = output.split('\n');
    const end = lines.findIndex((line) => line.includes(`--- FAIL: ${name} `));
    if (end < 0) return lines.slice(-30).join('\n');
    let start = end;
    while (start > 0 && !lines[start].startsWith(`=== RUN   ${name}`)) start -= 1;
    return lines.slice(Math.max(start, end - 30), end + 6).join('\n');
  }

  function sends(to, text) {
    try {
      const sent = JSON.parse(sh('attn', ['agent', 'msg', to, text.slice(0, messageChars), '--source-session', as, '--json']));
      if (sent.status !== 'refused') {
        log(`message to ${to}: ${sent.status}`);
        return true;
      }
      log(`message to ${to} refused: ${sent.detail}`);
    } catch (error) {
      log(`message to ${to} failed: ${error.stderr || error.message}`);
    }
    return false;
  }

  function message(culprit, text) {
    if (culprit?.session && sends(culprit.session, text)) return culprit.session;
    const reached = [culprit?.seed, tell].filter((to) => to && sends(to, text));
    if (!reached.length) throw new Error(`could tell nobody: ${text.split('\n')[0]}`);
    return reached.join(' and ');
  }

  function publish() {
    const [newest] = state.history;
    const red = Object.entries(state.red);
    const rows = red.map(([id, r]) => `| \`${id}\` | ${r.culprit ? `\`${short(r.culprit)}\` ${r.subject}` : r.note} | ${r.since} |`);
    const text = [
      '# rust-daemon-train, judged by the whole list',
      '',
      newest ? `**Newest judged tip:** \`${short(newest.tip)}\` ${newest.subject}: **${newest.verdict}** (${newest.at}, ${newest.minutes} min)` : 'No tip judged yet.',
      '',
      `Written by \`scripts/rust-train.mjs judge\` on ai-sandbox; the tests run on ${target}.`,
      ...(red.length ? ['', '## Red', '', '| Test | First red commit | Since |', '| --- | --- | --- |', ...rows] : []),
      ...(Object.keys(state.flaky).length
        ? ['', `## Failed once, then passed ${repeats} of ${repeats}`, '', ...Object.entries(state.flaky).map(([id, at]) => `- \`${id}\` at ${at}`)]
        : []),
      '',
      '## Earlier tips',
      '',
      '| Tip | Judged | Minutes | Verdict |',
      '| --- | --- | --- | --- |',
      ...state.history.slice(1, 30).map((h) => `| \`${short(h.tip)}\` ${h.subject} | ${h.at} | ${h.minutes} | ${h.verdict} |`),
      '',
    ].join('\n');
    const file = path.join(stateDir, 'train.md');
    fs.writeFileSync(file, text);
    sh('attn', ['seed', 'attach', seed, '--path', file, '--copy', '--session', as]);
  }

  function record(tip, verdict, started) {
    const { subject } = describe(tip);
    const at = new Date().toISOString().slice(0, 16).replace('T', ' ') + ' UTC';
    state.history = [{ tip, subject, verdict, at, minutes: Math.round((Date.now() - started) / 60_000) }, ...state.history].slice(0, 60);
    state.judged = tip;
    delete state.pending;
    save();
    publish();
    log(`${short(tip)} ${verdict}`);
  }

  function baseOf(tip) {
    const previous = state.judged || branch.replace('rust-daemon-train', 'main');
    return remote.git('merge-base', previous, tip);
  }

  const commitsBetween = (base, tip) => [base, ...remote.git('rev-list', '--reverse', '--first-parent', `${base}..${tip}`).split('\n').filter(Boolean)];

  const stepAt = (name, commit, again = '') => {
    const id = `${name}-${short(commit)}${again}`;
    return once(id, () => step(id, [name, commit]));
  };
  const tail = (output) => `\`\`\`\n${output.split('\n').slice(-60).join('\n')}\n\`\`\``;

  async function reportFailedStep(tip, name, what) {
    const again = await stepAt(name, tip, '-again');
    if (again.status === 0) return null;
    const commits = commitsBetween(baseOf(tip), tip);
    if ((await stepAt(name, commits[0])).status !== 0) {
      const base = describe(commits[0]);
      message(null, `rust-train-judge (s-6ck8ge): rust-daemon-train ${what} at \`${short(tip)}\` on ${target}, and so does \`${short(base.commit)}\`, the commit the judge compares with, so it names no first commit.\n\n${tail(again.output)}`);
      return base;
    }
    let good = 0;
    let bad = commits.length - 1;
    while (bad - good > 1) {
      const middle = Math.floor((good + bad) / 2);
      if ((await stepAt(name, commits[middle])).status === 0) good = middle;
      else bad = middle;
    }
    const culprit = describe(commits[bad]);
    message(culprit, `rust-train-judge (s-6ck8ge): \`${short(culprit.commit)}\` "${culprit.subject}" is the first commit of rust-daemon-train that ${what} on ${target}.\n\n${tail(again.output)}`);
    return culprit;
  }

  const checks = { clippy: 'make check-rust', compare: 'scripts/enginecompare-made-up.sh' };

  async function judgeChecks(tip) {
    remote.ssh('unshare --user --map-current-user --keep-caps --net true 2>/dev/null || sudo -n sysctl -q -w kernel.apparmor_restrict_unprivileged_userns=0');
    for (const [check, what] of Object.entries(checks)) {
      const result = await stepAt(check, tip);
      if (result.status === 0) delete state.checks[check];
      else if (!state.checks[check]) {
        const culprit = await reportFailedStep(tip, check, `fails ${what}`);
        if (culprit) state.checks[check] = { culprit: culprit.commit, what };
      }
      save();
    }
  }

  async function judgeTip(tip) {
    const { started } = state.pending;
    if ((await stepAt('build', tip)).status !== 0) {
      if (state.broken) return record(tip, 'does not build', started);
      const culprit = await reportFailedStep(tip, 'build', 'does not build');
      if (culprit) {
        state.broken = culprit.commit;
        return record(tip, `does not build since ${short(state.broken)}`, started);
      }
    }
    delete state.broken;
    await judgeChecks(tip);
    const listed = listAt(tip);
    const whole = await inRuns(tip, listed, 'whole');
    if (!Object.keys(whole.outcomes).length) {
      message(describe(tip), `rust-train-judge (s-6ck8ge): scripts/rust-target-tests.sh on \`${short(tip)}\` ended before it reported any test.\n\n\`\`\`\n${whole.output.split('\n').slice(-60).join('\n')}\n\`\`\``);
      return record(tip, 'the list did not run', started);
    }
    const failing = listed.filter((test) => {
      const seen = whole.outcomes[key(test)];
      return !seen || seen.failed;
    });
    const failingKeys = new Set(failing.map(key));
    for (const id of Object.keys(state.red)) if (!failingKeys.has(id)) delete state.red[id];
    const fresh = failing.filter((test) => !state.red[key(test)]);
    if (fresh.length) await attribute(tip, fresh, whole);
    const red = Object.keys(state.red).length;
    const verdicts = [
      ...Object.values(state.checks).map(({ culprit, what }) => `${what} fails since ${short(culprit)}`),
      ...(red ? [`${red} of ${listed.length} tests red`] : []),
    ];
    record(tip, verdicts.length ? `RED: ${verdicts.join(', ')}` : `green, ${listed.length} tests, check-rust and the comparer`, started);
  }

  async function attribute(tip, fresh, whole) {
    const base = baseOf(tip);
    const since = short(tip);
    const atTip = await redAt(tip, fresh, 'again');
    const flaky = fresh.filter((test) => !atTip.red.has(key(test)) && whole.outcomes[key(test)] && !state.flaky[key(test)]);
    const byAdder = new Map();
    for (const test of flaky) {
      const adder = listedBy(tip, test);
      byAdder.set(adder?.commit, { adder, tests: [...(byAdder.get(adder?.commit)?.tests ?? []), test] });
    }
    for (const { adder, tests } of byAdder.values()) {
      message(adder, `rust-train-judge (s-6ck8ge): these lines of scripts/rust-target-tests, added by your commit, failed once in the whole list at \`${since}\` and then passed ${repeats} of ${repeats} alone. Each is flaky or breaks only beside other tests.\n${tests.map((test) => `- ${key(test)}`).join('\n')}\n\n\`\`\`\n${excerpt(whole.output, tests[0].name)}\n\`\`\``);
      for (const test of tests) state.flaky[key(test)] = since;
    }
    const reproduced = fresh.filter((test) => atTip.red.has(key(test)));
    if (!reproduced.length) return;
    const atBase = await redAt(base, reproduced, 'before');
    const older = reproduced.filter((test) => atBase.red.has(key(test)));
    if (older.length) {
      message(null, `rust-train-judge (s-6ck8ge): these tests of scripts/rust-target-tests are red at \`${since}\` and were red already at \`${short(base)}\`, the commit the judge compares with, so it names no first red commit:\n${older.map((test) => `- ${key(test)} (${atTip.red.get(key(test))})`).join('\n')}\n\n\`\`\`\n${excerpt(atTip.output, older[0].name)}\n\`\`\``);
    }
    for (const test of older) state.red[key(test)] = { note: `already red at \`${short(base)}\``, since };
    const newer = reproduced.filter((test) => !atBase.red.has(key(test)));
    const found = await firstRed(newer, commitsBetween(base, tip), 'bisect');
    const byCommit = new Map();
    for (const { commit, tests } of found) byCommit.set(commit, [...(byCommit.get(commit) ?? []), ...tests]);
    for (const [commit, tests] of byCommit) {
      const culprit = describe(commit);
      const told = message(culprit, `rust-train-judge (s-6ck8ge): your commit \`${short(commit)}\` "${culprit.subject}" is the first red one of rust-daemon-train for ${tests.length} test(s) of scripts/rust-target-tests; the commit before it passes them.\n${tests.map((test) => `- ${key(test)} (${atTip.red.get(key(test))} at ${since})`).join('\n')}\n\nRun them: scripts/rust-train.mjs test ${short(tip)} ${tests.map((test) => test.name).join(' ')}\n\n\`\`\`\n${excerpt(atTip.output, tests[0].name)}\n\`\`\``);
      log(`told ${told} about ${short(commit)}: ${tests.map(key).join(', ')}`);
      for (const test of tests) state.red[key(test)] = { culprit: commit, subject: culprit.subject, since };
    }
  }

  function listedBy(tip, test) {
    const line = remote.git('log', '--format=%H', '-1', '--extended-regexp', `-G ${test.name}( |$)`, tip, '--', 'scripts/rust-target-tests');
    return line ? describe(line) : null;
  }

  async function watch() {
    fs.mkdirSync(path.join(stateDir, 'logs'), { recursive: true });
    let failures = 0;
    for (;;) {
      try {
        remote.ensureSource();
        remote.git('fetch', '--quiet', '--prune', 'origin');
        const newest = remote.git('rev-parse', branch);
        if (!state.pending && newest !== state.judged) state.pending = { tip: newest, started: Date.now(), done: {} };
        if (state.pending) await judgeTip(state.pending.tip);
        failures = 0;
      } catch (error) {
        failures += 1;
        log(error.stack ?? error.message);
        if (failures === 10) {
          try {
            message(null, `rust-train-judge (s-6ck8ge) has failed 10 times in a row and judges nothing: ${error.message}. journalctl --user -u ${serviceName} on ai-sandbox has the rest.`);
          } catch (unsent) {
            log(unsent.message);
          }
        }
      }
      await sleep(pollMs);
    }
  }

  return { watch };
}

function options(argv) {
  const found = {};
  for (let i = 0; i < argv.length; i += 2) found[argv[i].replace(/^--/, '')] = argv[i + 1];
  return found;
}

async function judgeCommand([action, ...argv]) {
  const given = options(argv);
  if (action === 'run') return judge(given).watch();
  if (action === 'stop') return void execFileSync('systemctl', ['--user', 'stop', serviceName], { stdio: 'inherit' });
  if (action === 'status') {
    execFileSync('bash', ['-c', `systemctl --user show -p ActiveState -p ActiveEnterTimestamp ${serviceName}; journalctl --user -u ${serviceName} -n 20 --no-pager; cat ${quote(path.join(stateDir, 'train.md'))} 2>/dev/null || true`], { stdio: 'inherit' });
    return;
  }
  if (action !== 'start' || !given.seed) throw new Error(usage);
  const as = given.as ?? sh('attn', ['presence', '--session-id']);
  const installed = path.join(stateDir, 'bin');
  fs.mkdirSync(installed, { recursive: true });
  for (const file of [script, guestScript]) fs.copyFileSync(file, path.join(installed, path.basename(file)));
  sh('systemd-run', [
    '--user', `--unit=${serviceName}`, '--collect', '--property=Restart=on-failure', '--property=RestartSec=60',
    `--setenv=PATH=${process.env.PATH}`,
    process.execPath, path.join(installed, path.basename(script)), 'judge', 'run',
    '--target', configuredTarget(), '--seed', given.seed, '--as', as, '--tell', given.tell ?? as,
  ]);
  console.log(`rust-train: ${serviceName} started; it sends messages as ${as}`);
}

const [command, ...given] = process.argv.slice(2);
const flags = { first: given.includes('--first') };
const argv = given.filter((arg) => arg !== '--first');
try {
  if (given.includes('--release'))
    throw new Error(
      'rust-train: a release compile of attnd peaks past the 14 GB the runner has for it: build it on oma, ' +
        '~/.cache/attn-rust-builds/heavy bash scripts/lib/rust-build-store.sh provide rust-attnd',
    );
  if (command === 'build') await buildCommand(flags, argv);
  else if (command === 'clippy' || command === 'compare') await checkCommand(flags, command, argv);
  else if (command === 'test') await testCommand(flags, argv);
  else if (command === 'judge') await judgeCommand(argv);
  else throw new Error(usage);
} catch (error) {
  console.error(error.stderr ? `${error.message}\n${error.stderr}` : error.message);
  process.exitCode = 1;
}
