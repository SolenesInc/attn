//! Logins and guarded settings kept in attn's Chromium before its key moved into the Keychain survive the move.
#![cfg(target_os = "macos")]

use std::path::Path;

use attn_app::browser::chrome::Secret;
use attn_app::browser::safe_storage::rekey;
use rusqlite::Connection;

const V11: &str = "763131";
const PASSWORD: &[u8] = b"made-up password";

/// `openssl enc -aes-128-cbc` of SHA-256(host) and a made-up value, under PBKDF2-SHA1 of a
/// password with Chromium's salt for a given data folder: the `OLD` ones of `mock_password`, the
/// `NEW` ones of [`PASSWORD`], and `OTHER` of neither.
const SHOP_OLD: &str = "12ad7f665b9a6570deac53050f35a2a5968c9a8f3e653e659c416606c30228c9ee5a515217b16e17f98bc36fd47b1352";
const SHOP_NEW: &str = "2ecaa33f46a6c9882642aeb4cc027201d33ff683e3572650eccb9a12ab958c7bbe06747df94b5045c24d1b32587fe36d";
const NEWS_OLD: &str = "dbe6d41f200a64982c90fb798eaa8ea9fe6a077726979a437ee0cee161c7b612205f6ca0c8355ed29da619c38dc68c17";
const NEWS_NEW: &str = "b0da524c8ff089ffcb00ba02e39d4b54c5647d1b657d319f543f29be14bcf9589a1dc341672df4fd5c59feeaf3022c59";
const OTHER: &str = "2e897d3bc5dc30ea31530420d761dc0171c170fc321ce75677c75f6ea82971bfbb0aa57f980c225cc6b95f196d3fb45a";

/// A guarded setting's hash as Chromium keeps it: the same encryption, of the SHA-256 of a made-up
/// setting, in base64.
const HASH_OLD: &str = "djExWDkRi+1ZXS9B0eE8qDFnnZpvFlYbzVXbv8ZNZBYUNGTcx8jP5Y1hjq90NdPbkJVg";
const HASH_NEW: &str = "djEx9p24PgzfuQWzV5mGRkqp4O1GG0yDDe6FEqrkFUcgJnDeJlH5crIM6lZfvrSjyr31";

fn guarded(hash: &str) -> String {
    format!(
        r#"{{"session":{{"restore_on_startup":1}},"z":"\u003C","a":1.50,"protection":{{"macs":{{"restore_on_startup_encrypted_hash":"{hash}"}}}}}}"#
    )
}

type Cookie = (&'static str, &'static str, &'static str);

fn put_store(at: &Path, cookies: &[Cookie]) {
    std::fs::create_dir_all(at.parent().expect("a folder")).expect("make a profile");
    let store = Connection::open(at).expect("make the store");
    store
        .execute_batch(
            "CREATE TABLE cookies(host_key TEXT NOT NULL, name TEXT NOT NULL,
               encrypted_value BLOB NOT NULL);",
        )
        .expect("make the table");
    for (host, name, sealed) in cookies {
        let put = format!("INSERT INTO cookies VALUES(?1, ?2, x'{V11}{sealed}')");
        store.execute(&put, [host, name]).expect("put a cookie");
    }
}

fn kept(at: &Path) -> Vec<(String, String)> {
    let store = Connection::open(at).expect("the store");
    let mut cookies = store
        .prepare("SELECT name, lower(hex(substr(encrypted_value, 4))) FROM cookies ORDER BY rowid")
        .expect("the cookies");
    let rows = cookies.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.expect("the cookies")
        .collect::<Result<_, _>>()
        .expect("each cookie")
}

#[test]
fn what_the_mock_keychains_key_encrypted_moves_to_the_new_key_and_everything_else_stays() {
    let profiles = tempfile::tempdir().expect("a temporary folder");
    let work = profiles.path().join("profile-work/Cookies");
    let home = profiles.path().join("profile-home/Network/Cookies");
    put_store(
        &work,
        &[
            (".shop.test", "login", SHOP_OLD),
            ("news.test", "empty", NEWS_OLD),
            (".shop.test", "moved-before-a-crash", SHOP_NEW),
            (".shop.test", "under-another-key", OTHER),
        ],
    );
    let odd = "INSERT INTO cookies VALUES('odd.test', 'odd', 'text')";
    let store = Connection::open(&work).expect("the store");
    store.execute(odd, []).expect("put a row that is no cookie");
    put_store(&home, &[(".shop.test", "login", SHOP_OLD)]);
    std::fs::create_dir(profiles.path().join("no-cookies-yet")).expect("make a folder");

    let settings = profiles.path().join("profile-work/Secure Preferences");
    std::fs::write(&settings, guarded(HASH_OLD)).expect("put the guarded settings");

    let named = |name: &str, sealed: &str| (name.to_owned(), sealed.to_owned());
    let moved = [
        named("login", SHOP_NEW),
        named("empty", NEWS_NEW),
        named("moved-before-a-crash", SHOP_NEW),
        named("under-another-key", OTHER),
        named("odd", "74"),
    ];
    for start in ["the first start", "a later start"] {
        rekey(profiles.path(), &Secret::new(PASSWORD.to_vec())).expect("the cookies move");
        assert_eq!(kept(&work), moved, "{start}");
        assert_eq!(kept(&home), [named("login", SHOP_NEW)], "{start}");
        let settings = std::fs::read_to_string(&settings).expect("the guarded settings");
        assert_eq!(settings, guarded(HASH_NEW), "{start}");
    }

    let never_run = profiles.path().join("never-run");
    rekey(&never_run, &Secret::new(PASSWORD.to_vec())).expect("no profiles, nothing to move");
}
