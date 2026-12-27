//! A place in a finished executable where `scripts/stamp-build` writes what the build is: a commit compiled in would
//! compile again with each commit. A program holds one slot in a `#[used]` static.

const SLOT_BYTES: usize = 4096;
const MAGIC_BYTES: usize = 32;

pub type Slot = [u8; SLOT_BYTES];

/// The same bytes as in Go's executable, so one tool patches them all.
pub const EMPTY: Slot = {
    let magic = *b"attn-buildinfo-slot-v1:\x9f\x2c\xd4\x71\x08\xe3\x55\xb6\x1a";
    let mut slot = [0; SLOT_BYTES];
    let mut at = 0;
    while at < MAGIC_BYTES {
        slot[at] = magic[at];
        at += 1;
    }
    slot
};

/// None when nobody patched the slot, or its content is not that many whole values.
pub fn values<const COUNT: usize>(slot: &'static Slot) -> Option<[String; COUNT]> {
    // The compiler knows the bytes it wrote, not the ones that a patch put in their place.
    let slot = unsafe { std::ptr::read_volatile(slot) };
    let (size, data) = length(&slot[MAGIC_BYTES..])?;
    if size == 0 {
        return None;
    }
    let mut data = data.get(..size)?;
    let mut values = [const { String::new() }; COUNT];
    for value in &mut values {
        let (size, rest) = length(data)?;
        *value = String::from_utf8_lossy(rest.get(..size)?).into_owned();
        data = &rest[size..];
    }
    data.is_empty().then_some(values)
}

fn length(data: &[u8]) -> Option<(usize, &[u8])> {
    let (length, rest) = data.split_first_chunk()?;
    Some((u32::from_le_bytes(*length) as usize, rest))
}
