//! Alone in its file, because it changes the environment of the process.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::os::unix::fs::PermissionsExt;

use attn_network::desktopentry::{self, Entry};

#[tokio::test]
async fn an_entry_is_installed_over_an_earlier_one_told_to_the_desktop_and_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (data, tools) = (dir.path().join("data"), dir.path().join("tools"));
    fs::create_dir(&tools).unwrap();
    unsafe {
        std::env::set_var("XDG_DATA_HOME", &data);
        std::env::set_var("PATH", &tools);
    }
    let entry = |exec: &str| Entry {
        app_name: "attn-lx".into(),
        exec: exec.into(),
        scheme: "attn-lx".into(),
    };
    let report = desktopentry::install(&entry("/old/attn-app")).await;
    let report = report.unwrap();
    let path = data.join("applications/attn-lx-handler.desktop");
    assert_eq!(report.path, path.to_str().unwrap());
    assert_eq!(report.ran, [""; 0]);
    let both = ["update-desktop-database", "xdg-mime"];
    assert_eq!(report.missing_tools, both);

    let told = dir.path().join("told");
    for tool in both {
        let script = format!("#!/bin/sh\necho {tool} \"$@\" >>'{}'\n", told.display());
        fs::write(tools.join(tool), script).unwrap();
        fs::set_permissions(tools.join(tool), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let entry = entry("/new/attn-app");
    let report = desktopentry::install(&entry).await.unwrap();
    assert_eq!(
        (report.ran, report.missing_tools),
        (both.map(String::from).to_vec(), vec![])
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), entry.render().unwrap());
    let applications = path.parent().unwrap();
    assert_eq!(fs::read_dir(applications).unwrap().count(), 1);

    assert_eq!(desktopentry::remove("attn-lx").await, Ok(true));
    assert_eq!(desktopentry::remove("attn-lx").await, Ok(false));
    assert!(!path.exists());
    let folder = applications.display();
    let wanted = [
        format!("update-desktop-database {folder}"),
        "xdg-mime default attn-lx-handler.desktop x-scheme-handler/attn-lx".into(),
        format!("update-desktop-database {folder}"),
    ];
    let told = fs::read_to_string(told).unwrap();
    assert_eq!(told.lines().collect::<Vec<_>>(), wanted);
}
