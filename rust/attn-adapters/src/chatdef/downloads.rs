use std::collections::BTreeMap;

use attn_network::download::Archive;
use serde::Serialize;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Download {
    pub version: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub archives: BTreeMap<String, Archive>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub npm: Vec<String>,
}

fn of_archives(version: &str, archives: &[(&str, &str, &str)]) -> Download {
    let archive = |(platform, url, digest): &(&str, &str, &str)| {
        let archive = Archive {
            url: url.to_string(),
            digest: digest.to_string(),
        };
        (platform.to_string(), archive)
    };
    Download {
        version: version.into(),
        archives: archives.iter().map(archive).collect(),
        npm: Vec::new(),
    }
}

fn of_npm(version: &str, packages: &[&str]) -> Download {
    Download {
        version: version.into(),
        archives: BTreeMap::new(),
        npm: packages.iter().map(|name| name.to_string()).collect(),
    }
}

/// The agy Google's updater named newest on 2026-12-09; agy updates itself in place once it runs.
pub fn antigravity_cli() -> Download {
    of_archives(
        "1.5.27",
        &[
            (
                "linux-amd64",
                "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-x64/cli_linux_x64.tar.gz",
                "sha512:10e4b681c388e020d56f25e07c1838d5dee2a23a57b2cd36bc354c02a58d212b6cbc3b0b7e713c8acd697ac1e74317abbd60aeebb6351ae21c3a158c7ecef8be",
            ),
            (
                "linux-arm64",
                "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/linux-arm/cli_linux_arm64.tar.gz",
                "sha512:a3fd0c0844122e9c49471dca97064a34767291243466465be87ade0a258c2f3f36b206b3d0b3c4d281464a8541f56f8675c179952bb258b75d018b95e4d2bf23",
            ),
            (
                "darwin-arm64",
                "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-arm/cli_mac_arm64.tar.gz",
                "sha512:3a6b3b50c27d2977439518818bfedb18f76df7248be7b0a9fe8cfdc2fd70e1fdd761be1fff08ef58311f9b90484ae80cf169d00a4925ecbdd8307875423b1ff2",
            ),
            (
                "darwin-amd64",
                "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.27-6126849739325440/darwin-x64/cli_mac_x64.tar.gz",
                "sha512:bb9490c4279769d4e5a0c9e8719ef16e77a40815bc42f5ea5a7f67c6b93148d39c8e8ced5faacdd225532967f7b42bf6363dd525b9974a443bd0d30f5e75289a",
            ),
        ],
    )
}

pub fn open_code() -> Download {
    of_archives(
        "2.4.5",
        &[
            (
                "darwin-arm64",
                "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-arm64.zip",
                "sha256:97077ee772f5ec5f6a5ab9c8365b1022c3fe83368f4aec83d38eb544dfb3400e",
            ),
            (
                "darwin-amd64",
                "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-x64.zip",
                "sha256:22dd67fc7d02acae1e9d0a3241fc39212aad43357bfee97bd2344f8da2bf1c86",
            ),
            (
                "linux-amd64",
                "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-x64.tar.gz",
                "sha256:51a439e5522d4dd05c2ac8e97cf3cfddeffdc3d4116f644acb901741d940fdff",
            ),
            (
                "linux-arm64",
                "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-arm64.tar.gz",
                "sha256:d9728b00903624972871c9c19d5c66a1851f8499d532c93666acf5a465454a5e",
            ),
        ],
    )
}

pub fn codex_acp() -> Download {
    of_npm(
        "2.13.0",
        &[
            "@agentclientprotocol/codex-acp@2.13.0",
            "@openai/codex@0.172.0",
        ],
    )
}

pub fn pi_acp() -> Download {
    of_npm(
        "0.0.36",
        &["pi-acp@0.0.36", "@earendil-works/pi-coding-agent@1.3.0"],
    )
}
