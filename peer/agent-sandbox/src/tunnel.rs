//! Streams between a confined command and the peer, over files.
//!
//! Local sockets and pipes to other programs are closed to confined commands, and Windows closes
//! loopback as well. Files work everywhere and open nothing new: the command writes to `up` and can
//! only read `down`. Each frame is one file, moved into place when complete: a tag byte and data.
//!
//! The command controls `up`, so the peer opens what it finds there without following links.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// First frame of a stream: the request, as JSON.
pub const OPEN: u8 = b'O';
pub const DATA: u8 = b'D';
/// The command has nothing more to send.
pub const END: u8 = b'Z';
/// Text for the command's stderr.
pub const ERR: u8 = b'E';
/// Start of an HTTP answer, as JSON.
pub const HEAD: u8 = b'H';
/// Last frame of a stream: the exit code, as text.
pub const EXIT: u8 = b'X';

pub const MAX_DATA: usize = 256 * 1024;
const MAX_FRAME: u64 = MAX_DATA as u64 + 1;
/// Frames on their way before the sender waits for the reader.
pub const WINDOW: u64 = 32;

pub fn frame_path(dir: &Path, id: &str, n: u64) -> PathBuf {
    dir.join(format!("{id}.{n}"))
}

/// Where the command says how many frames it has read.
pub fn ack_path(up: &Path, id: &str) -> PathBuf {
    up.join(format!("{id}.ack"))
}

pub fn write_frame(path: &Path, tag: u8, data: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let tmp = path.with_file_name(name);
    let mut f = File::create(&tmp)?;
    f.write_all(&[tag])?;
    f.write_all(data)?;
    drop(f);
    std::fs::rename(&tmp, path)
}

fn open_plain(path: &Path) -> io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        o.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    o.open(path)
}

/// The frame at `path`, or `None` while it is not there yet.
pub fn read_frame(path: &Path) -> io::Result<Option<(u8, Vec<u8>)>> {
    let f = match open_plain(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        // Windows: still being moved into place or scanned.
        Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = f.metadata()?;
    if !meta.file_type().is_file() || meta.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not a frame"));
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    f.take(MAX_FRAME).read_to_end(&mut buf)?;
    if buf.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty frame"));
    }
    let tag = buf.remove(0);
    Ok(Some((tag, buf)))
}

/// The command's end of a stream.
#[derive(Clone)]
pub struct Stream {
    up: PathBuf,
    down: PathBuf,
    id: String,
    sent: u64,
    read: u64,
}

impl Stream {
    /// Start a stream through the tunnel in `dir`.
    pub fn open(dir: &Path, request: &[u8]) -> io::Result<Self> {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let id = format!("{:x}-{now:x}-{n:x}", std::process::id());
        let mut s = Self { up: dir.join("up"), down: dir.join("down"), id, sent: 0, read: 0 };
        s.send(OPEN, request)?;
        Ok(s)
    }

    fn check_open(&self) -> io::Result<()> {
        if self.down.is_dir() {
            return Ok(());
        }
        Err(io::Error::new(io::ErrorKind::BrokenPipe, "git access ended together with the command that started it"))
    }

    pub fn send(&mut self, tag: u8, data: &[u8]) -> io::Result<()> {
        if self.sent >= WINDOW {
            let old = frame_path(&self.up, &self.id, self.sent - WINDOW);
            let mut wait = Wait::default();
            while old.exists() {
                self.check_open()?;
                wait.pause();
            }
        }
        write_frame(&frame_path(&self.up, &self.id, self.sent), tag, data)?;
        self.sent += 1;
        Ok(())
    }

    pub fn recv(&mut self) -> io::Result<(u8, Vec<u8>)> {
        let path = frame_path(&self.down, &self.id, self.read);
        let mut wait = Wait::default();
        loop {
            if let Some(f) = read_frame(&path)? {
                self.read += 1;
                write_frame(&ack_path(&self.up, &self.id), DATA, self.read.to_string().as_bytes())?;
                return Ok(f);
            }
            self.check_open()?;
            wait.pause();
        }
    }
}

/// Short pauses first, longer ones when nothing happens.
#[derive(Default)]
pub struct Wait(u32);

impl Wait {
    pub fn next(&mut self) -> Duration {
        self.0 += 1;
        Duration::from_millis(if self.0 < 50 { 2 } else { 20 })
    }

    fn pause(&mut self) {
        std::thread::sleep(self.next());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_plain_files() {
        let dir = std::env::temp_dir().join(format!("agent-tunnel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.0");
        assert!(read_frame(&p).unwrap().is_none());
        write_frame(&p, DATA, b"hello").unwrap();
        assert_eq!(read_frame(&p).unwrap().unwrap(), (DATA, b"hello".to_vec()));
        std::fs::write(dir.join("big"), vec![b'D'; MAX_DATA + 2]).unwrap();
        assert!(read_frame(&dir.join("big")).is_err());
        assert!(read_frame(&dir).is_err() || cfg!(windows));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&p, dir.join("link")).unwrap();
            assert!(read_frame(&dir.join("link")).is_err());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
