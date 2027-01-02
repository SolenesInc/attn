use std::env::consts;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use attn_test_programs::write_program;
use serde_json::json;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::watched::Watched;

/// Stands in for the releases of attnx on GitHub. Each holds the program that the test names.
pub struct AttnxReleases {
    url: String,
    folder: TempDir,
    newest: Arc<Watched<Newest>>,
}

#[derive(Default)]
struct Newest {
    manifest: Vec<u8>,
    archive: Vec<u8>,
}

impl AttnxReleases {
    pub(crate) fn serve(folder: TempDir) -> AttnxReleases {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", door.local_addr().unwrap());
        let newest = Arc::new(Watched::<Newest>::default());
        let serving = newest.clone();
        thread::spawn(move || {
            while let Ok((client, _)) = door.accept() {
                answer(client, &serving);
            }
        });
        AttnxReleases {
            url,
            folder,
            newest,
        }
    }

    pub(crate) fn address(&self) -> String {
        format!("{}/attnx.json", self.url)
    }

    /// Makes the program the newest release, which says that it speaks the protocol.
    pub fn publish(&self, version: &str, protocol: i64, program: &str) {
        let folder = self.folder.path().join(version);
        fs::create_dir_all(&folder).unwrap();
        let script = format!("#!/bin/sh\nexec '{program}' \"$@\"\n");
        write_program(folder.join("attnx"), script, 0o755);
        let mut pack = Command::new("tar");
        let packed = pack
            .arg("-czf-")
            .arg("-C")
            .arg(&folder)
            .arg("attnx")
            .output();
        let archive = packed.unwrap().stdout;
        let sum = Sha256::digest(&archive);
        let digest: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
        let manifest = json!({
            "version": version,
            "protocol": protocol,
            "archives": {platform(): {
                "url": format!("{}/{version}.tar.gz", self.url),
                "digest": format!("sha256:{digest}"),
            }},
        });
        self.newest.change(|newest| {
            *newest = Newest {
                manifest: manifest.to_string().into(),
                archive,
            };
        });
    }
}

/// As the releases of attnx name this machine.
fn platform() -> String {
    let system = consts::OS.replace("macos", "darwin");
    let machine = consts::ARCH.replace("x86_64", "amd64");
    format!("{system}-{}", machine.replace("aarch64", "arm64"))
}

fn answer(mut client: TcpStream, newest: &Watched<Newest>) {
    let lines = BufReader::new(&client).lines().map_while(Result::ok);
    let head: Vec<_> = lines.take_while(|line| !line.is_empty()).collect();
    let wants_manifest = head.first().is_some_and(|get| get.contains("/attnx.json"));
    let body = newest.change(|newest| match wants_manifest {
        true => newest.manifest.clone(),
        false => newest.archive.clone(),
    });
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = client
        .write_all(head.as_bytes())
        .and_then(|()| client.write_all(&body));
}
