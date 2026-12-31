use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use attn_foundation::unixsock::{SocketDirKind, socket_dir};

use crate::World;

/// The process of the attnx that serves all chats of a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttnxServer {
    pid: i32,
}

impl AttnxServer {
    pub fn kill(self) {
        self.signal(libc::SIGKILL);
    }

    /// Keeps it from doing anything more, as when it hangs.
    pub fn freeze(self) {
        self.signal(libc::SIGSTOP);
    }

    fn signal(self, signal: i32) {
        assert_eq!(unsafe { libc::kill(self.pid, signal) }, 0);
    }
}

impl World {
    /// The servers that listen now, one for each profile whose chats use one.
    pub fn attnx_servers(&self) -> Vec<AttnxServer> {
        let folder = socket_dir(SocketDirKind::AttnxServer, self.data().to_str().unwrap());
        let sockets = fs::read_dir(folder).into_iter().flatten();
        let sockets = sockets.map(|socket| socket.unwrap().path());
        let listening = sockets.filter_map(|socket| UnixStream::connect(socket).ok());
        let mut servers: Vec<_> = listening
            .map(|end| AttnxServer { pid: peer_of(&end) })
            .collect();
        servers.sort_by_key(|server| server.pid);
        servers
    }

    pub fn attnx_server(&self) -> AttnxServer {
        let servers = self.attnx_servers();
        assert_eq!(servers.len(), 1, "{servers:?}");
        servers[0]
    }

    /// The database of each profile whose chats have a server.
    pub fn attnx_databases(&self) -> Vec<PathBuf> {
        let folders = fs::read_dir(self.data().join("chat-databases"));
        let folders = folders.into_iter().flatten();
        let files = folders.map(|folder| folder.unwrap().path().join("attnx.db"));
        let mut files: Vec<_> = files.filter(|file| file.exists()).collect();
        files.sort();
        files
    }
}

#[cfg(target_os = "linux")]
fn peer_of(end: &UnixStream) -> i32 {
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    read_option(end, libc::SOL_SOCKET, libc::SO_PEERCRED, &mut peer);
    peer.pid
}

#[cfg(target_os = "macos")]
fn peer_of(end: &UnixStream) -> i32 {
    let mut pid = 0;
    read_option(end, libc::SOL_LOCAL, libc::LOCAL_PEERPID, &mut pid);
    pid
}

fn read_option<T>(end: &UnixStream, level: i32, option: i32, into: &mut T) {
    let mut size = libc::socklen_t::try_from(size_of::<T>()).unwrap();
    let into = std::ptr::from_mut(into).cast();
    let read = unsafe { libc::getsockopt(end.as_raw_fd(), level, option, into, &raw mut size) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
}
