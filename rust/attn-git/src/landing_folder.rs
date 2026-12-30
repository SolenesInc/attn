use attn_rt::files::Fs;

use crate::git::read_origin_url;
use crate::{Error, Result, disk};

/// Removes an empty folder that is in the way, and refuses one that holds something.
pub fn free_landing_folder(fs: &Fs, path: &str) -> Result<()> {
    let taken = |why: String| {
        let refusal = format!("{path} is taken: {why}; nothing was cloned");
        Err(Error::new(refusal))
    };
    let entries = match disk::read_dir(fs, path) {
        Ok(entries) => entries,
        Err(err) if err.not_found() => return Ok(()),
        Err(err) => return taken(err.to_string()),
    };
    if entries.is_empty() {
        return disk::remove(fs, path);
    }
    let origin = read_origin_url(fs, path);
    if !origin.is_empty() {
        return taken(format!("it holds a clone of {origin}"));
    }
    let names = entries.iter().take(3);
    let names: Vec<_> = names
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    if let [name] = &names[..] {
        return taken(format!("it holds {name}"));
    }
    let (count, names) = (entries.len(), names.join(", "));
    taken(format!("it holds {count} entries, such as {names}"))
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "test code exercises runtime and filesystem primitives directly"
    )]

    use attn_rt::files;

    use super::*;

    #[tokio::test]
    async fn a_clone_lands_only_where_nothing_is() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let free = |path: String| files::run(move |fs| free_landing_folder(fs, &path));
        let refused = |why: Result<()>| why.unwrap_err().to_string();

        free(at("missing")).await.unwrap();
        std::fs::create_dir(at("empty")).unwrap();
        free(at("empty")).await.unwrap();
        assert!(!std::fs::exists(at("empty")).unwrap());

        std::fs::create_dir(at("elsewhere")).unwrap();
        std::os::unix::fs::symlink(at("elsewhere"), at("link")).unwrap();
        free(at("link")).await.unwrap();
        assert!(std::fs::symlink_metadata(at("link")).is_err());
        assert!(std::fs::exists(at("elsewhere")).unwrap());

        std::fs::create_dir(at("one")).unwrap();
        std::fs::write(at("one/b"), "").unwrap();
        let one = at("one");
        let want = format!("{one} is taken: it holds b; nothing was cloned");
        assert_eq!(refused(free(one.clone()).await), want);

        for name in ["a", "d", "c"] {
            std::fs::write(at(&format!("one/{name}")), "").unwrap();
        }
        let want =
            format!("{one} is taken: it holds 4 entries, such as a, b, c; nothing was cloned");
        assert_eq!(refused(free(one).await), want);
        assert!(std::fs::exists(at("one/b")).unwrap());

        let clone = at("clone");
        std::fs::create_dir_all(at("clone/.git")).unwrap();
        let config = "[remote \"origin\"]\n\turl = git@github.com:o/r.git\n";
        std::fs::write(at("clone/.git/config"), config).unwrap();
        let want = format!(
            "{clone} is taken: it holds a clone of git@github.com:o/r.git; nothing was cloned"
        );
        assert_eq!(refused(free(clone).await), want);
    }
}
