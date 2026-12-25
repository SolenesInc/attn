use std::cell::RefCell;
use std::process::Command;

use rune::Tx;

use crate::markdown::links::{file_url, is_web, scheme};

const OPENER: &str = if cfg!(target_os = "macos") {
    "/usr/bin/open"
} else {
    "xdg-open"
};

thread_local! {
    static RECORDED: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub fn record_system_links() {
    RECORDED.set(Some(Vec::new()));
}

pub fn take_system_links() -> Vec<String> {
    RECORDED.with_borrow_mut(|r| r.as_mut().map(std::mem::take).unwrap_or_default())
}

/// Opens `link` with what the system has for its scheme.
pub(crate) fn open(link: &str, tx: &mut Tx) -> Result<(), String> {
    let link = link.trim();
    if let Some(path) = file_url(link) {
        return tx.open_path(path).map_err(|why| why.to_string());
    }
    let scheme = scheme(link).ok_or("it names no scheme")?;
    if is_web(link) || scheme.eq_ignore_ascii_case("mailto") {
        return tx.open_url(link).map_err(|why| why.to_string());
    }
    if RECORDED.with_borrow_mut(|r| r.as_mut().map(|r| r.push(link.to_owned())).is_some()) {
        return Ok(());
    }
    let mut opener = Command::new(OPENER)
        .arg(link)
        .spawn()
        .map_err(|why| why.to_string())?;
    let _ = rune::task::spawn("system-link", move || drop(opener.wait()));
    Ok(())
}
