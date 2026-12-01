import fs from 'node:fs';
import path from 'node:path';
import { execFile, execFileSync, spawn } from 'node:child_process';
import { LinuxDriver } from './linuxDriver.mjs';
import { MacOSDriver } from './macosDriver.mjs';
import { NativeAppDriver } from './nativeAppDriver.mjs';
import { appExecutableInAppTree, instanceCliEnv, instanceForAppPath } from './harnessInstance.mjs';

const UNAVAILABLE_DESKTOP_BUS_ADDRESS = 'unix:path=/dev/null';

function delay(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function spawnDetached(executablePath, env, appPath, logPath) {
  const logFd = fs.openSync(logPath, 'wx');
  let child;
  try {
    child = spawn(executablePath, [], {
      detached: true,
      stdio: ['ignore', logFd, logFd],
      env: instanceCliEnv(instanceForAppPath(appPath), env ?? {}),
    });
  } finally {
    fs.closeSync(logFd);
  }
  const exited = new Promise((resolve) => {
    child.once('exit', (code, signal) => resolve({ code, signal }));
    child.once('error', (error) => resolve({ code: null, signal: null, error }));
  });
  child.unref();
  return { spawned: true, pid: Number.isInteger(child.pid) ? child.pid : null, child, exited, logPath };
}

function positivePid(value) {
  return Number.isInteger(value) && value > 0 ? value : null;
}

function resolvedPath(candidate) {
  try {
    return fs.realpathSync(candidate);
  } catch {
    return candidate;
  }
}

// Mirrors sameExecutable in cmd/attnd/instance.go: /proc/<pid>/exe is already
// resolved, so a symlinked install root matches only once both sides are.
function sameExecutable(a, b) {
  return a === b || resolvedPath(a) === resolvedPath(b);
}

const DELETED_IMAGE_SUFFIX = ' (deleted)';
// A macvm guest's app answered parked at the first check in every launch, locked or not (1-2 ms).
const PARKED_LIMIT_MS = 10_000;

function executableOfPid(pid, procRoot) {
  const exeLink = path.join(procRoot, String(pid), 'exe');
  try {
    return fs.realpathSync(exeLink);
  } catch {}
  try {
    // An app running out of a replaced install tree is still ours: Linux marks
    // the unlinked image and realpath fails, the path stays the one we spawned.
    const raw = fs.readlinkSync(exeLink);
    return raw.endsWith(DELETED_IMAGE_SUFFIX) ? raw.slice(0, -DELETED_IMAGE_SUFFIX.length) : raw;
  } catch {
    return null;
  }
}

// Node reaps the child it spawned, so an unexited handle proves the pid still
// names that process rather than a stranger that reused the number.
function spawnedOwnedPid(launch) {
  if (!launch?.spawned) {
    return null;
  }
  const pid = positivePid(launch.pid);
  if (!pid) {
    return null;
  }
  const child = launch.child;
  if (child && (child.exitCode !== null || child.signalCode !== null)) {
    return null;
  }
  return pid;
}

async function waitForParkedWindow(driver, client, visiblePx) {
  const screens = await driver.screens();
  const startedAt = Date.now();
  let seen;
  do {
    seen = await client.request('get_window_bounds').catch((error) => ({ error: error.message }));
    const showing = seen.logicalBounds && Math.max(0, ...screens.map((screen) => overlapWidth(seen.logicalBounds, screen)));
    if (showing !== undefined && showing <= visiblePx) {
      console.log(`[RealAppHarness] Parked window after ${Date.now() - startedAt} ms: ${JSON.stringify(seen.logicalBounds)}`);
      return;
    }
    await delay(150);
  } while (Date.now() - startedAt < PARKED_LIMIT_MS);
  throw new Error(`The app did not park its window with ${visiblePx} points on screen within ${PARKED_LIMIT_MS} ms: ${JSON.stringify({ seen, screens })}`);
}

function overlapWidth(window, screen) {
  const overlapsVertically = window.y < screen.y + screen.height && screen.y < window.y + window.height;
  const width = Math.min(window.x + window.width, screen.x + screen.width) - Math.max(window.x, screen.x);
  return overlapsVertically ? Math.max(0, width) : 0;
}

const darwinPlatform = {
  os: 'darwin',

  appExecutableInTree(appPath) {
    return appPath.endsWith('.app') ? appExecutableInAppTree(appPath, 'darwin') : appPath;
  },

  appCliInTree(appPath) {
    return appPath.endsWith('.app')
      ? path.join(appPath, 'Contents', 'MacOS', 'attn')
      : path.join(path.dirname(appPath), 'attn');
  },

  appBuildIdentityInTree(appPath) {
    return appPath.endsWith('.app')
      ? path.join(appPath, 'Contents', 'Resources', 'build-identity.json')
      : path.join(path.dirname(appPath), 'build-identity.json');
  },

  createWindowDriver(options) {
    return new MacOSDriver(options);
  },

  async placeWindow(driver, { parkPx, client }) {
    if (parkPx > 0) {
      await waitForParkedWindow(driver, client, parkPx);
    }
  },

  readClipboard() {
    try {
      return execFileSync('pbpaste', { encoding: 'utf8' });
    } catch {
      return '';
    }
  },

  writeClipboard(text) {
    execFileSync('pbcopy', { input: text });
  },

  tabVisitsControls() {
    try {
      const mode = execFileSync('defaults', ['read', '-g', 'AppleKeyboardUIMode'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
      return (Number.parseInt(mode, 10) & 2) !== 0;
    } catch {
      return false;
    }
  },

  async launchApp({ appPath, env = null, logPath }) {
    return spawnDetached(this.appExecutableInTree(appPath), { ...env, MAC_APP_QUIET: '1' }, appPath, logPath);
  },

  async requestQuit({ bundleId }) {
    await new MacOSDriver({ bundleId }).runInputDriver(['quit_wait']);
  },

  ownedPids({ manifestPid = null, launch = null }) {
    const pid = spawnedOwnedPid(launch);
    return { pids: pid ? [pid] : [], staleManifest: Boolean(manifestPid && manifestPid !== pid) };
  },

};

const linuxPlatform = {
  os: 'linux',

  appExecutableInTree(appPath) {
    return path.join(appPath, 'bin', 'attn-app');
  },

  appCliInTree(appPath) {
    return path.join(appPath, 'bin', 'attn');
  },

  appBuildIdentityInTree(appPath) {
    return path.join(appPath, 'resources', 'build-identity.json');
  },

  createWindowDriver(options) {
    return new LinuxDriver(options);
  },

  // Without a window manager (Xvfb) GTK opens the window at its 800x600
  // minimum; two split panes need the configured 1200x800 to both stay live.
  async placeWindow(driver, { pid }) {
    try {
      const bounds = await driver.setWindowBounds({ x: 0, y: 0, width: 1200, height: 800 }, { pid });
      await driver.parkPointerBeside(bounds);
    } catch (error) {
      console.warn(`[RealAppHarness] Window placement failed: ${error?.message || error}`);
    }
  },

  // xclip exits non-zero on an empty selection, so only a missing binary is
  // reported: a silent '' there reads as "the copy did not happen".
  readClipboard() {
    try {
      return execFileSync('xclip', ['-selection', 'clipboard', '-o'], { encoding: 'utf8' });
    } catch (error) {
      if (error?.code === 'ENOENT') {
        throw new Error('xclip is required to read the clipboard on Linux; install it on the runner');
      }
      return '';
    }
  },

  writeClipboard(text) {
    // xclip forks a holder child that inherits stdio; ignoring it keeps execFileSync from hanging.
    execFileSync('xclip', ['-selection', 'clipboard', '-in'], { input: text, stdio: ['pipe', 'ignore', 'ignore'] });
  },

  tabVisitsControls() {
    return true;
  },

  launchEnvironment(env = null) {
    return {
      DBUS_SESSION_BUS_ADDRESS: UNAVAILABLE_DESKTOP_BUS_ADDRESS,
      AT_SPI_BUS_ADDRESS: UNAVAILABLE_DESKTOP_BUS_ADDRESS,
      ...env,
    };
  },

  async launchApp({ appPath, env = null, logPath }) {
    return spawnDetached(this.appExecutableInTree(appPath), this.launchEnvironment(env), appPath, logPath);
  },

  async requestQuit({ pids = [] }) {
    for (const pid of pids) {
      if (!positivePid(pid)) {
        continue;
      }
      try {
        process.kill(pid, 'SIGTERM');
      } catch {
      }
    }
  },

  // The spawn is this run's own evidence; a manifest pid outlives the app that
  // wrote it, so it is signalled only while it still runs our executable.
  ownedPids({ appPath, manifestPid = null, launch = null, procRoot = '/proc' }) {
    const spawned = spawnedOwnedPid(launch);
    const pids = spawned ? [spawned] : [];
    const claimed = positivePid(manifestPid);
    if (!claimed || claimed === spawned) {
      return { pids, staleManifest: false };
    }
    const exe = executableOfPid(claimed, procRoot);
    if (exe && sameExecutable(exe, this.appExecutableInTree(appPath))) {
      pids.push(claimed);
      return { pids, staleManifest: false };
    }
    return { pids, staleManifest: true };
  },

};

export function appPlatformFor(platform = process.platform) {
  return platform === 'darwin' ? darwinPlatform : linuxPlatform;
}

export const appPlatform = appPlatformFor();

export async function observeProcessExits(pids, { env, timeoutMs }) {
  const script = `
import ctypes, json, os, select, sys
pids = json.loads(sys.argv[1])
if sys.platform == 'linux':
    libc = ctypes.CDLL(None, use_errno=True)
    fds = []
    for pid in pids:
        fd = libc.pidfd_open(pid, 0)
        if fd < 0:
            raise OSError(ctypes.get_errno(), 'pidfd_open(%s)' % pid)
        fds.append(fd)
    print('ready', flush=True)
    for fd in fds:
        select.select([fd], [], [])
        os.close(fd)
else:
    queue = select.kqueue()
    for pid in pids:
        queue.control([select.kevent(pid, filter=select.KQ_FILTER_PROC, flags=select.KQ_EV_ADD | select.KQ_EV_ONESHOT, fflags=select.KQ_NOTE_EXIT)], 0)
    print('ready', flush=True)
    remaining = set(pids)
    while remaining:
        for event in queue.control(None, len(remaining)):
            remaining.discard(event.ident)
    queue.close()
print('exited', flush=True)
`;
  let readyResolve;
  let readyReject;
  const ready = new Promise((resolve, reject) => { readyResolve = resolve; readyReject = reject; });
  const completed = new Promise((resolve, reject) => {
    const child = execFile('python3', ['-c', script, JSON.stringify(pids)], { env, timeout: timeoutMs }, (error, stdout, stderr) => {
      if (error) {
        const failure = new Error(`Process exit observation failed for ${pids}: ${error.message}\n${stderr}`);
        readyReject(failure);
        reject(failure);
      } else {
        resolve(stdout.trim());
      }
    });
    let output = '';
    child.stdout.on('data', (chunk) => {
      output += chunk;
      if (output.includes('ready\n')) readyResolve();
    });
  });
  completed.catch(() => {});
  await ready;
  return { completed };
}

export function createWindowDriver({ appPath, client }) {
  return new NativeAppDriver({ client, window: appPlatform.createWindowDriver({ appPath, client }) });
}

export function appExecutableInTree(appPath) {
  return appPlatform.appExecutableInTree(appPath);
}

export function appCliInTree(appPath) {
  return appPlatform.appCliInTree(appPath);
}

export function appBuildIdentityInTree(appPath) {
  return appPlatform.appBuildIdentityInTree(appPath);
}

export function tabVisitsControls() {
  return appPlatform.tabVisitsControls();
}

export { delay };
