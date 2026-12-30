//! What the crate asks of servers over HTTP.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use attn_foundation::http::Proxies;
use attn_network::download::{self, Archive};
use attn_network::http::client;
use attn_rt::CancelCtx;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

async fn answer(mut conn: TcpStream, status: &str, content: &[u8]) {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(conn.read_u8().await.unwrap());
    }
    let length = content.len();
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
    conn.write_all(head.as_bytes()).await.unwrap();
    conn.write_all(content).await.unwrap();
}

#[tokio::test]
async fn a_socks_proxy_is_asked_for_a_server_by_its_name() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = format!("socks5://{}", listener.local_addr().unwrap());
    let proxying = async {
        let (mut conn, _) = listener.accept().await.unwrap();
        let mut greeting = [0; 3];
        conn.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 1, 0]);
        conn.write_all(&[5, 0]).await.unwrap();
        let mut asked = [0; 17];
        conn.read_exact(&mut asked).await.unwrap();
        assert_eq!(&asked, b"\x05\x01\x00\x03\x0acloud.test\x00\x50");
        let connected = [5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        conn.write_all(&connected).await.unwrap();
        answer(conn, "200 OK", b"through").await;
    };
    let asking = async {
        let client = client(Proxies::new(&proxy, "", "")).await.unwrap();
        let answer = client.get("http://cloud.test/").send().await.unwrap();
        answer.text().await.unwrap()
    };
    let ((), text) = tokio::join!(proxying, asking);
    assert_eq!(text, "through");
}

/// Installs `content`, a gzipped tar archive that a server answers with `status`.
async fn unpacked(status: &str, content: &[u8]) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let archive = Archive {
        url: format!("http://{}/tool.tar.gz", listener.local_addr().unwrap()),
        digest: format!("sha256:{}", hex_of(&Sha256::digest(content))),
    };
    let dir = tempfile::tempdir().unwrap();
    let [scratch, into] = ["scratch", "into"].map(|name| {
        let path = dir.path().join(name);
        std::fs::create_dir(&path).unwrap();
        path.to_str().unwrap().to_string()
    });
    let ctx = CancelCtx::background();
    let answering = async {
        let (conn, _) = listener.accept().await.unwrap();
        answer(conn, status, content).await;
    };
    let unpacking = download::unpacked(&ctx, &archive, &scratch, &into);
    let ((), done) = tokio::join!(answering, unpacking);
    done.map_err(|why| why.replace(&archive.url, "URL"))
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test]
async fn an_archive_with_a_sparse_file_is_refused() {
    let packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut archive = tar::Builder::new(packed);
    let sparse = [("GNU.sparse.major", &b"1"[..]), ("GNU.sparse.minor", b"0")];
    archive.append_pax_extensions(sparse).unwrap();
    let mut header = tar::Header::new_ustar();
    header.set_size(4);
    header.set_mode(0o755);
    archive
        .append_data(&mut header, "tool", &b"part"[..])
        .unwrap();
    let content = archive.into_inner().unwrap().finish().unwrap();
    let refused = unpacked("200 OK", &content).await.unwrap_err();
    assert!(
        refused.ends_with("tool is a sparse file, which attn does not unpack"),
        "{refused}"
    );
}

#[tokio::test]
async fn a_refusal_names_the_reason_that_the_server_gave() {
    let refused = unpacked("530 Origin DNS Error", b"").await;
    assert_eq!(refused.unwrap_err(), "URL answered 530 Origin DNS Error");
}
