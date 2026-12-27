use std::sync::Arc;

use super::SoundPlayer;

pub(crate) fn native_player() -> Arc<dyn SoundPlayer> {
    Arc::new(imp::NativePlayer::new())
}

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::RefCell;

    use objc2::AnyThread;
    use objc2::rc::Retained;
    use objc2_app_kit::NSSound;
    use objc2_foundation::{NSData, NSString};

    use super::super::{PlayRequest, SoundPlayer, SoundSource, packs};

    const MAX_RETAINED: usize = 8;

    thread_local! {
        static PLAYING: RefCell<Vec<Retained<NSSound>>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) struct NativePlayer;

    impl NativePlayer {
        pub(super) fn new() -> NativePlayer {
            NativePlayer
        }
    }

    impl SoundPlayer for NativePlayer {
        fn play(&self, request: &PlayRequest) {
            let volume = request.volume.clamp(0.0, 1.0);
            if volume <= 0.0 {
                return;
            }
            let started = match &request.sound {
                SoundSource::BuiltIn { pack, channel } => {
                    play_bytes(packs::embedded_wav(*pack, *channel), volume)
                }
                SoundSource::System(name) => {
                    play_file(&format!("/System/Library/Sounds/{name}.aiff"), volume)
                }
                SoundSource::CustomFile(path) => path
                    .to_str()
                    .is_some_and(|path_str| play_file(path_str, volume)),
            };
            if !started && !matches!(request.sound, SoundSource::BuiltIn { .. }) {
                let (pack, channel) = request.fallback;
                let _ = play_bytes(packs::embedded_wav(pack, channel), volume);
            }
        }
    }

    fn play_file(path: &str, volume: f32) -> bool {
        let Some(sound) = NSSound::initWithContentsOfFile_byReference(
            NSSound::alloc(),
            &NSString::from_str(path),
            true,
        ) else {
            return false;
        };
        start_sound(sound, volume)
    }

    fn play_bytes(bytes: &[u8], volume: f32) -> bool {
        let data = NSData::with_bytes(bytes);
        let Some(sound) = NSSound::initWithData(NSSound::alloc(), &data) else {
            return false;
        };
        start_sound(sound, volume)
    }

    fn start_sound(sound: Retained<NSSound>, volume: f32) -> bool {
        sound.setVolume(volume);
        if !sound.play() {
            return false;
        }
        PLAYING.with_borrow_mut(|playing| {
            playing.retain(|existing| existing.isPlaying());
            while playing.len() >= MAX_RETAINED {
                let oldest = playing.remove(0);
                let _ = oldest.stop();
            }
            playing.push(sound);
        });
        true
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;

    use super::super::{PlayRequest, SoundPlayer, SoundSource, packs};

    const MAX_RETAINED: usize = 8;
    const PIPEWIRE_PLAYER: &str = "pw-play";
    const PULSEAUDIO_PLAYER: &str = "paplay";

    pub(super) struct NativePlayer {
        children: Mutex<Vec<Child>>,
    }

    impl NativePlayer {
        pub(super) fn new() -> NativePlayer {
            NativePlayer {
                children: Mutex::new(Vec::new()),
            }
        }

        fn track(&self, child: Child) {
            if let Ok(mut children) = self.children.lock() {
                children.retain_mut(|existing| matches!(existing.try_wait(), Ok(None)));
                while children.len() >= MAX_RETAINED {
                    let mut oldest = children.remove(0);
                    let _ = oldest.kill();
                    let _ = oldest.wait();
                }
                children.push(child);
            }
        }
    }

    impl SoundPlayer for NativePlayer {
        fn play(&self, request: &PlayRequest) {
            let volume = request.volume.clamp(0.0, 1.0);
            if volume <= 0.0 {
                return;
            }
            let file = match &request.sound {
                SoundSource::CustomFile(path) if path.is_file() => Some(path.clone()),
                SoundSource::BuiltIn { pack, channel } => {
                    cached_wav(packs::embedded_wav(*pack, *channel))
                }
                SoundSource::System(_) | SoundSource::CustomFile(_) => {
                    let (pack, channel) = request.fallback;
                    cached_wav(packs::embedded_wav(pack, channel))
                }
            };
            let Some(file) = file else {
                return;
            };
            if let Some(child) = spawn_player(&file, volume) {
                self.track(child);
            }
        }

        fn can_play(&self) -> bool {
            [PIPEWIRE_PLAYER, PULSEAUDIO_PLAYER]
                .into_iter()
                .any(on_path)
        }
    }

    fn on_path(program: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|folder| folder.join(program).is_file())
        })
    }

    fn spawn_player(file: &Path, volume: f32) -> Option<Child> {
        let pw_volume = format!("{volume:.3}");
        match Command::new(PIPEWIRE_PLAYER)
            .args(["--volume", &pw_volume])
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => return Some(child),
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(_) => return None,
        }
        let pa_volume = ((volume * 65536.0).round() as u32).to_string();
        Command::new(PULSEAUDIO_PLAYER)
            .args(["--volume", &pa_volume])
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    }

    fn cached_wav(bytes: &[u8]) -> Option<PathBuf> {
        let dir = cache_dir();
        let hash = fnv1a64(bytes);
        let path = dir.join(format!("{hash:016x}.wav"));
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
            return Some(path);
        }
        std::fs::create_dir_all(&dir).ok()?;
        let tmp = dir.join(format!("{hash:016x}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, bytes).ok()?;
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            if !std::fs::metadata(&path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
                return None;
            }
        }
        Some(path)
    }

    fn cache_dir() -> PathBuf {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("attn").join("sounds");
        }
        if let Some(home) = crate::frame::folders().home {
            return home.join(".cache").join("attn").join("sounds");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home)
                .join(".cache")
                .join("attn")
                .join("sounds");
        }
        std::env::temp_dir().join("attn-sounds")
    }

    fn fnv1a64(bytes: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
}
