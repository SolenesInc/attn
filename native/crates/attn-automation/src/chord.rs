use rune::{Chord, ChordKey, ChordMod, Key, KeyEvent, KeyPlatform, Mods};

/// The key event the keyboard sends for `chord` on `platform`: "mod+shift+k" is ⇧⌘K on
/// macOS and Ctrl+Shift+K on Linux.
pub fn key_event(chord: &Chord, platform: KeyPlatform) -> Result<KeyEvent, String> {
    let mods = mods_of(chord.mods_on(platform), platform)?;
    let key = match chord.key() {
        ChordKey::Char(c) if (mods.cmd || mods.ctrl) && mods.shift && !c.is_alphanumeric() => {
            Key::Command(shifted(c))
        }
        ChordKey::Char(c) if mods.cmd || mods.ctrl => Key::Command(c),
        ChordKey::Char(c) if mods.shift => Key::Text(shifted(c).to_string()),
        ChordKey::Char(c) => Key::Text(c.to_string()),
        ChordKey::Enter => Key::Enter,
        ChordKey::Tab => Key::Tab,
        ChordKey::Escape => Key::Escape,
        ChordKey::Backspace => Key::Backspace,
        ChordKey::Delete => Key::Delete,
        ChordKey::Home => Key::Home,
        ChordKey::End => Key::End,
        ChordKey::PageUp => Key::PageUp,
        ChordKey::PageDown => Key::PageDown,
        ChordKey::Left => Key::Left,
        ChordKey::Right => Key::Right,
        ChordKey::Up => Key::Up,
        ChordKey::Down => Key::Down,
        ChordKey::Function(n) => Key::Function(n),
        other => return Err(format!("no key event for {other:?}")),
    };
    Ok(KeyEvent { key, mods })
}

/// The modifiers `held` names as a chord does, "mod+shift" or "alt", that a keyboard holds
/// down on `platform`. Empty holds none.
pub fn held_mods(held: &str, platform: KeyPlatform) -> Result<Mods, String> {
    let named = held
        .split('+')
        .filter(|name| !name.is_empty())
        .map(|name| match name {
            "mod" => Ok(ChordMod::Primary),
            "ctrl" => Ok(ChordMod::Ctrl),
            "alt" => Ok(ChordMod::Alt),
            "shift" => Ok(ChordMod::Shift),
            "super" => Ok(ChordMod::Super),
            other => Err(format!(
                "no modifier {other:?}; modifiers: mod, ctrl, alt, shift, super"
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    mods_of(named, platform)
}

/// Rune reads a held ⌘ or Ctrl as the machine it was built for reports it. A process that acts as
/// another platform holds the primary modifier alone as `cmd`, which Rune reads the same anywhere.
fn mods_of(named: Vec<ChordMod>, platform: KeyPlatform) -> Result<Mods, String> {
    let own = platform == KeyPlatform::current();
    let with_ctrl = named.contains(&ChordMod::Ctrl);
    let mut mods = Mods::default();
    for m in named {
        match m {
            ChordMod::Primary => {
                mods.cmd = true;
                if platform == KeyPlatform::Mac {
                    mods.logo = own || with_ctrl;
                } else {
                    mods.ctrl = own || with_ctrl;
                }
            }
            ChordMod::Ctrl => mods.ctrl = true,
            ChordMod::Alt => mods.alt = true,
            ChordMod::Shift => mods.shift = true,
            ChordMod::Super => mods.logo = true,
            ChordMod::Hyper => return Err("a key event cannot hold Hyper".to_string()),
        }
    }
    Ok(mods)
}

/// What a US layout types for `c` with Shift.
fn shifted(c: char) -> char {
    let (plain, shifted) = ("`1234567890-=[]\\;',./", "~!@#$%^&*()_+{}|:\"<>?");
    plain
        .chars()
        .position(|p| p == c)
        .and_then(|i| shifted.chars().nth(i))
        .unwrap_or(c.to_ascii_uppercase())
}
