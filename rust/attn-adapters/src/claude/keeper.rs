use std::collections::HashMap;

use attn_harness::harness::{Keeper, KeptFile};
use attn_rt::files::Fs;

use super::ClaudeHarness;
use super::cli::{conversation_files, is_conversation_id};

impl Keeper for ClaudeHarness {
    fn conversation_files(&self, fs: &Fs, ids: &[String]) -> HashMap<String, Vec<String>> {
        conversation_files(fs, ids)
    }

    fn classify_file(&self, id: &str, name: &str) -> KeptFile {
        let parts: Vec<&str> = name.split('/').collect();
        let valid = parts.iter().all(|part| !matches!(*part, "" | "." | ".."));
        if !is_conversation_id(id) || !valid {
            return KeptFile::None;
        }
        match parts[..] {
            [".claude", "projects", _, file] if file.strip_suffix(".jsonl") == Some(id) => {
                KeptFile::Main
            }
            [".claude", "file-history", of, ..] if of == id => KeptFile::Auxiliary,
            [".claude", "projects", _, of, ..] if of == id => KeptFile::Auxiliary,
            _ => KeptFile::None,
        }
    }
}
