# Every build in a folder that a machine keeps takes the same cargo, whatever the PATH of the agent that starts it. mbx
# sets HOST_CC, and Cargo then builds every C library and what uses it again. 2026-12-27, ai-sandbox: 51 of 371 crates,
# more than 4 minutes, each time a build with mbx followed one without it.
# Sets machine_cargo to mbx or cargo; name the folder after it.
use_the_machines_cargo() {
  local mbx
  export RUSTC_WRAPPER=
  for mbx in "$HOME/.local/share/mise/command-wrappers/bin" "$HOME/.local/share/mbx/bin"; do
    [ -x "$mbx/cargo" ] || continue
    machine_cargo=mbx
    # With views, mbx moves the target folder into its own store, where its clean-up deletes the oldest ones.
    export PATH="$mbx:$PATH" MBX_INCREMENTAL=1 MBX_SHARE_OUT_DIR=0 MBX_SHARE_WORKSPACE_ROOT=0 MBX_TARGET_VIEWS=false
    return 0
  done
  machine_cargo=cargo
}
