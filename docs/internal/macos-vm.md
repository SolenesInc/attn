# macOS VM

`scripts/vm` runs this checkout's Mac app in a headless macOS VM with no host
folders, clipboard, Keychain, tokens, or signing identity (built on
`scripts/macvm`; run either with no arguments for commands and flags).

## When to use the VM vs the host

- **Use the VM** for every Mac app window you open, drive through automation,
  screenshot, or record (PR clips, guide footage, Attn Lens checks). An agent on
  Linux reaches it by opening a shell on the Mac with
  `attn terminal open --host <mac>` (`home` when the Mac is the home, else the
  Mac's machine name) and running `scripts/vm` from a worktree there.
- **Stay on the host** for:
  - CLI, daemon, and wire checks (no window opened);
  - speed, memory, CPU, and frame-presentation budgets (VM numbers are not
    representative and Metal writes `present_ms: null` on every frame);
  - feel checks and anything needing the signed bundle or real attn;
  - smooth high-fps recordings (VM recordings cap around ~22 fps light / ~11 fps
    heavy output);
  - `drive-attn` recipes and `createScenarioRunner` scenarios (parked,
    focus-free host launch until seed `s-6ktd3v` lands).

## Hygiene

- Never run `scripts/macvm stop` on a shared VM unless you own all holders
  (`scripts/macvm ls` shows holders; up to 4 agents share each of macOS's 2
  allowed VMs). Use `scripts/macvm up --alone` when you need exclusive guest
  access (real focus, system input, or Keychain isolation).
- Publish clips from the host with `./scripts/pr-evidence.sh publish`.
- See [Native app automation](native-app.md#automation) for `drive` actions.

## Guest quirks

- The guest plays no sound (`afplay` hangs), so check audio playback on the
  host. AVPlayer does show a video's picture in the guest.
- Right after boot, captures can fail with `could not create image from display`;
  retry.
- **Frozen guest display:** the guest window server can stop presenting new
  frames while the app keeps drawing. Trust `drive find`/`wait` over a still;
  if a still looks stale, run
  `scripts/macvm exec open -a Applications/attn-<instance>.app` and capture again.
- If the launchd reaper stopped an idle VM (`~/.local/state/macvm/stops.log`),
  rerun `scripts/vm up`.
