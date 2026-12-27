//! The Notebook sync program that this daemon carries. The updater of an older attn installs three files and knows of no
//! fourth, so the program travels inside attnd.

use std::fs::Permissions;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use attn_rt::{files, process};
use sha2::{Digest, Sha256};

/// Empty in a build that was made without the program.
static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/attn-notebook-sync.zst"));

/// `scripts/check-attnd-carries-sync.sh` looks for these words in the program before anything packs it.
const CARRIED: &str = concat!(
    "attn-notebook-sync sha256:",
    env!("ATTN_NOTEBOOK_SYNC_SHA256")
);

const SHA256: &str = CARRIED.split_at("attn-notebook-sync sha256:".len()).1;

const NAME: &str = "attn-notebook-sync";

const FOLDER: &str = "sync-program";

/// Where the program is, written there now when it is not.
pub async fn installed(data_root: &str) -> Result<String, String> {
    if PACKED.is_empty() {
        return Err("this build of attn has no Notebook sync program".into());
    }
    let folder = filepath::join(&[data_root, FOLDER]);
    files::run(move |fs| install(fs, &folder))
        .await
        .map_err(|err| format!("install the Notebook sync program: {}", os_error(&err)))
}

fn install(fs: &Fs, folder: &str) -> std::io::Result<String> {
    let own = filepath::join(&[folder, SHA256]);
    let program = filepath::join(&[&own, NAME]);
    let is_whole = |held: Vec<u8>| hex(&Sha256::digest(held)) == SHA256;
    if !fs.read(&program).is_ok_and(is_whole) {
        fs.create_dir_all(&own, 0o700)?;
        let unpacked = zstd::decode_all(PACKED)?;
        let _no_start_holds_it_open = process::hold_starts();
        let (mut file, unfinished) = fs.create_temp(&own, ".unfinished-")?;
        file.write_all(&unpacked)?;
        file.set_permissions(Permissions::from_mode(0o700))?;
        file.sync_all()?;
        files::close(file)?;
        fs.rename(unfinished, &program)?;
    }
    for other in fs.read_dir(folder)? {
        if other.file_name() != SHA256 {
            let _ = fs.remove_dir_all(other.path());
        }
    }
    Ok(program)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
