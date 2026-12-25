#!/usr/bin/env node
import { execFileSync, spawn } from 'node:child_process';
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

<commit> can be . for the worktree as it is, with what is not committed and new files.
attnd is built in debug: a release compile of it does not fit the runner. --first puts a job ahead of the
others, which go ahead of test --all. Jobs go on beside a landing, held to half of the runner.

The runner is the ssh target of git config attn.rustStore.`;

const script = fs.realpathSync(process.argv[1]);
const guestScript = path.join(path.dirname(script), 'rust-train-guest.sh');
const runnerSource = 'rust-train-judge/source';

const sh = (command, args, options = {}) =>
  execFileSync(command, args, { encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['pipe', 'pipe', 'pipe'], ...options }).trim();
const quote = (value) => `'${String(value).replaceAll("'", `'\\''`)}'`;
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
        log(chunk);
      });
    }
    return new Promise((resolve) => child.on('close', (status) => resolve({ status, output })));
  }

  return { target, git, ensureSource, guest };
}

function parseList(text) {
  return text
    .split('\n')
    .filter((line) => line && !line.startsWith('#'))
    .map((line) => line.split(/\s+/))
    .filter(([, name]) => name)
    .map(([pkg, name, mark = '']) => ({ pkg, name, mark }));
}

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

const jobOf = ({ first }, { all = false } = {}) => [first ? 'first' : all ? 'whole' : 'later', laneOfCaller()];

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
  else throw new Error(usage);
} catch (error) {
  console.error(error.stderr ? `${error.message}\n${error.stderr}` : error.message);
  process.exitCode = 1;
}
