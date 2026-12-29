#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/drive-attn-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/.agents/skills/drive-attn" "$work/scripts" "$work/app/scripts/real-app-harness/fixtures" "$work/home"
cp -R "$root/.agents/skills/drive-attn/scripts" "$work/.agents/skills/drive-attn/"
cp "$root/scripts/mock-github.mjs" "$work/scripts/"
cp "$root/app/scripts/real-app-harness/fixtures/github-snapshot.json" "$work/app/scripts/real-app-harness/fixtures/"
cd "$work"
git init -q
cat > attn <<'SH'
#!/usr/bin/env bash
set -eu
case "$1 $2" in
  'instance-env '*) echo "export ATTN_INSTANCE=$2" ;;
  'instance resolve') jq -n --arg name "$ATTN_INSTANCE" '{instance:$name,dataDir:("data-"+$name),appPath:"app-path",appLocalDataDir:"app-data",mockGitHubPort:0}' ;;
  'daemon ensure') mkdir -p "data-$ATTN_INSTANCE" ;;
  'instance clean') [ "$3" = "$ATTN_INSTANCE" ]; rmdir "data-$3" ;;
  *) exit 1 ;;
esac
SH
cat > scripts/blood <<'SH'
#!/usr/bin/env bash
printf '%s\n' '#!/bin/sh' 'echo "{\"outposts\":[]}"' > "$5"
chmod +x "$5"
SH
chmod +x attn scripts/blood
PATH="$(dirname "$(node -p process.execPath)"):$PATH"
export HOME="$work/home" ANDROID_SERIAL=borrowed
python3 - <<'PY'
import os, signal, subprocess, uuid
from pathlib import Path

run = '.agents/skills/drive-attn/scripts/run.sh'
name = 'dr' + uuid.uuid4().hex[:8]
env = Path('/tmp/drive-attn-' + name + '.env')
data = Path('data-' + name)
start = '''
./attn daemon ensure
printf 'export STEP=second\\n' >> "$DRIVE_ENV"
bash -ec '. "$1"; [ "$STEP" = second ]; test -d "data-$ATTN_INSTANCE"' bash "$DRIVE_ENV"
mkfifo "$ATTN_TOOL_HOME/hold"
read -r helper < <(
  if [[ $(uname -s) = Linux ]]; then
    exec setsid nohup bash -c 'echo $$; exec cat "$ATTN_TOOL_HOME/hold"' 2>/dev/null
  fi
  exec bash -c 'trap "" TERM; echo $$; exec cat "$ATTN_TOOL_HOME/hold"'
)
echo "ready $ATTN_TOOL_HOME $helper $HANDSET"
read -r finish
'''
for code in (-signal.SIGKILL, 0, 17):
    script = start + f'exit {code}'
    with subprocess.Popen([run, name, script], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as owner:
        ready = owner.stdout.readline().strip()
        assert ready.startswith('ready '), ready
        _, path, helper, phone = ready.split()
        assert phone == 'borrowed'
        tools = Path(path)
        helper = int(helper)
        os.kill(helper, 0)
        if code < 0:
            owner.kill()
        else:
            if code == 0:
                assert subprocess.call([run, name, 'exit 0']) != 0
                assert env.exists() and data.exists() and tools.exists()
            owner.stdin.write('finish\n')
            owner.stdin.flush()
        output = owner.stdout.read()
        assert owner.wait() == code, output
        try:
            os.kill(helper, signal.SIGKILL)
        except ProcessLookupError:
            pass
        else:
            raise AssertionError(f'helper {helper} survived exit {code}')
        assert not env.exists() and not data.exists() and not tools.exists(), output

data.mkdir()
assert subprocess.call([run, name, 'exit 0']) != 0
assert data.is_dir() and not env.exists()
for reserved in ('default', 'dev', 'none'):
    assert subprocess.call([run, reserved, 'exit 0']) != 0
print('drive-attn: owner death, success, failure and isolation OK')
PY
