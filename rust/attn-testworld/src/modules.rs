use std::fs;
use std::path::PathBuf;

use attn_protocol::{ModulePushResult, ModuleShowResult};
use attn_test_programs::write_program;
use serde_json::json;

use crate::World;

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
    /// Pushes a module from a folder of the person's own. A file that starts with `#!` can be run.
    pub fn push_module(&self, name: &str, files: &[(&str, &str)]) {
        let folder = self.path(name);
        fs::create_dir_all(&folder).unwrap();
        for (file, content) in files {
            let path = folder.join(file);
            match content.starts_with("#!") {
                true => write_program(path, content, 0o755),
                false => fs::write(path, content).unwrap(),
            }
        }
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
