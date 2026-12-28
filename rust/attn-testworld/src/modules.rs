use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use attn_protocol::{ModulePushResult, ModuleShowResult};
use attn_test_programs::write_program;
use serde_json::json;

use crate::World;

pub fn can_be_run(file: &Path) -> bool {
    fs::metadata(file).unwrap().permissions().mode() & 0o111 != 0
}

/// A folder where the home saves a name of a module's data, so that the home cannot write that name.
pub struct FailingModuleData {
    saved: PathBuf,
    aside: PathBuf,
}

impl FailingModuleData {
    pub fn mend(self) {
        fs::remove_dir_all(&self.saved).unwrap();
        fs::rename(self.aside, self.saved).unwrap();
    }
}

impl World {
    /// Writes a folder of the person's own, such as a plugin's checkout. A file that starts with `#!` can be run.
    pub fn write_folder(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let folder = self.path(name);
        for (file, content) in files {
            let path = folder.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            match content.starts_with("#!") {
                true => write_program(path, content, 0o755),
                false => fs::write(path, content).unwrap(),
            }
        }
        folder
    }

    /// Pushes a module from a folder of the person's own. A file that starts with `#!` can be run.
    pub fn push_module(&self, name: &str, files: &[(&str, &str)]) {
        let folder = self.write_folder(name, files);
        let push = json!({"folder": folder});
        self.client().run::<ModulePushResult>("module push", push);
    }

    /// The name must have a saved value.
    pub fn fail_module_data(&self, module: &str, name: &str) -> FailingModuleData {
        let show = json!({"module": module});
        let shown: ModuleShowResult = self.client().run("module show", show);
        let folder = PathBuf::from(shown.module.folder.unwrap());
        let data = folder.with_file_name(".data").join(module);
        let saved = data.join(format!("{name}.json"));
        let aside = self.path(&format!("{module}-{name}.json"));
        fs::rename(&saved, &aside).unwrap();
        fs::create_dir_all(saved.join("in-the-way")).unwrap();
        FailingModuleData { saved, aside }
    }
}
