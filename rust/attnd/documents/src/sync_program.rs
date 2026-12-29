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

const PREFIX: &str = "attn-notebook-sync sha256:";

const NAME: &str = "attn-notebook-sync";

const FOLDER: &str = "sync-program";

#[cfg(not(target_os = "macos"))]
mod carried {
    static PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/attn-notebook-sync.zst"));

    /// `scripts/check-attnd-carries-sync.sh` looks for these words in the program before anything packs it.
    const CARRIED: &str = concat!(
        "attn-notebook-sync sha256:",
        env!("ATTN_NOTEBOOK_SYNC_SHA256")
    );

    pub(super) fn payload() -> Option<(&'static str, &'static [u8])> {
        if PACKED.is_empty() {
            return None;
        }
        let sha256 = CARRIED.split_at(super::PREFIX.len()).1;
        Some((sha256, PACKED))
    }

    pub(super) fn unpack(packed: &[u8]) -> std::io::Result<Vec<u8>> {
        zstd::decode_all(packed)
    }
}

#[cfg(target_os = "macos")]
mod carried {
    use std::ffi::c_char;
    use std::io::Read;

    use flate2::read::GzDecoder;

    const SHA256_HEX_LEN: usize = 64;

    unsafe extern "C" {
        fn _dyld_get_image_header(image_index: u32) -> *const u8;
        fn getsectiondata(
            mhp: *const u8,
            segname: *const c_char,
            sectname: *const c_char,
            size: *mut libc::c_ulong,
        ) -> *const u8;
    }

    pub(super) fn payload() -> Option<(&'static str, &'static [u8])> {
        let mut size: libc::c_ulong = 0;
        let ptr = unsafe {
            let header = _dyld_get_image_header(0);
            if header.is_null() {
                return None;
            }
            getsectiondata(
                header,
                c"__DATA".as_ptr(),
                c"__attn_sync".as_ptr(),
                &mut size,
            )
        };
        if ptr.is_null() || size == 0 {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(ptr, size as usize) };
        let rest = bytes.strip_prefix(super::PREFIX.as_bytes())?;
        if rest.len() <= SHA256_HEX_LEN {
            return None;
        }
        let (hex_bytes, packed) = rest.split_at(SHA256_HEX_LEN);
        let sha256 = std::str::from_utf8(hex_bytes).ok()?;
        if !sha256
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            return None;
        }
        Some((sha256, packed))
    }

    pub(super) fn unpack(packed: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut unpacked = Vec::new();
        GzDecoder::new(packed).read_to_end(&mut unpacked)?;
        Ok(unpacked)
    }
}

/// Where the program is, written there now when it is not.
pub async fn installed(data_root: &str) -> Result<String, String> {
    let Some((sha256, packed)) = carried::payload() else {
        return Err("this build of attn has no Notebook sync program".into());
    };
    let folder = filepath::join(&[data_root, FOLDER]);
    files::run(move |fs| install(fs, &folder, sha256, packed))
        .await
        .map_err(|err| format!("install the Notebook sync program: {}", os_error(&err)))
}

fn install(fs: &Fs, folder: &str, sha256: &str, packed: &[u8]) -> std::io::Result<String> {
    let own = filepath::join(&[folder, sha256]);
    let program = filepath::join(&[&own, NAME]);
    let is_whole = |held: &[u8]| hex(&Sha256::digest(held)) == sha256;
    if !fs.read(&program).is_ok_and(|held| is_whole(&held)) {
        fs.create_dir_all(&own, 0o700)?;
        let unpacked = carried::unpack(packed)?;
        if !is_whole(&unpacked) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Notebook sync program checksum mismatch",
            ));
        }
        let _no_start_holds_it_open = process::hold_starts();
        let (mut file, unfinished) = fs.create_temp(&own, ".unfinished-")?;
        file.write_all(&unpacked)?;
        file.set_permissions(Permissions::from_mode(0o700))?;
        file.sync_all()?;
        files::close(file)?;
        fs.rename(unfinished, &program)?;
    }
    for other in fs.read_dir(folder)? {
        if other.file_name() != sha256 {
            let _ = fs.remove_dir_all(other.path());
        }
    }
    Ok(program)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
