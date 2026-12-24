use std::sync::Arc;

use super::error::Error;
use super::transport::Channel;

const READ_SIZE: usize = 32 << 10;

/// Reads a channel a line or a frame at a time. A read that is dropped while it waits loses nothing.
pub(super) struct Lines {
    channel: Arc<Channel>,
    held: Vec<u8>,
    at: usize,
}

impl Lines {
    pub fn new(channel: Arc<Channel>) -> Lines {
        Lines {
            channel,
            held: Vec::new(),
            at: 0,
        }
    }

    pub async fn next(&mut self) -> Result<Vec<u8>, Error> {
        let mut searched = 0;
        loop {
            let held = &self.held[self.at..];
            if let Some(end) = held[searched..].iter().position(|byte| *byte == b'\n') {
                return Ok(self.take(searched + end + 1));
            }
            searched = held.len();
            self.fill().await?;
        }
    }

    pub async fn exact(&mut self, count: usize) -> Result<Vec<u8>, Error> {
        self.has(count).await?;
        Ok(self.take(count))
    }

    /// The next bytes, left for the read after.
    pub async fn peek<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.has(N).await?;
        let mut head = [0; N];
        head.copy_from_slice(&self.held[self.at..self.at + N]);
        Ok(head)
    }

    async fn has(&mut self, count: usize) -> Result<(), Error> {
        while self.held.len() - self.at < count {
            self.fill().await?;
        }
        Ok(())
    }

    fn take(&mut self, count: usize) -> Vec<u8> {
        let taken = self.held[self.at..self.at + count].to_vec();
        self.at += count;
        if self.at == self.held.len() {
            self.held = Vec::new();
            self.at = 0;
        }
        taken
    }

    async fn fill(&mut self) -> Result<(), Error> {
        self.held.drain(..self.at);
        self.at = 0;
        match self.channel.read_onto(&mut self.held, READ_SIZE).await? {
            0 if self.held.is_empty() => Err(Error::eof()),
            0 => Err(Error::unexpected_eof()),
            _ => Ok(()),
        }
    }
}
