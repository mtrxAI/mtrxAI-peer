//! The confined side of Git's network access.
//!
//! Git runs inside the sandbox, without the user's keys and passwords. When it talks to a server it
//! starts this program, which passes the conversation through the [tunnel](crate::tunnel) to the
//! peer. The peer adds the credentials and decides which repositories may be used.
//!
//! - SSH: this is Git's SSH command; the peer runs the real `ssh`.
//! - HTTPS: this is the remote helper for `mtrxai::https://…` (addresses are rewritten by the
//!   configuration the peer writes). It starts Git's own HTTP helper against a small server in this
//!   process, which hands every request to the peer.

use crate::tunnel::{self, Stream};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

pub const SSH_ARG: &str = "--mtrxai-git-ssh";
pub const HTTPS_ARG: &str = "--mtrxai-git-https";
/// Name of the remote helper: Git looks for `git-remote-<this>`.
pub const REMOTE_HELPER: &str = "mtrxai";
/// Folder of the tunnel.
pub const DIR_VAR: &str = "MTRXAI_GIT_DIR";

/// Headers of a request that reach the server.
pub const UP_HEADERS: &[&str] =
    &["accept", "accept-encoding", "accept-language", "content-type", "content-encoding", "content-length", "git-protocol", "user-agent", "authorization"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Request {
    Ssh {
        /// `[user@]host`
        destination: String,
        port: Option<u16>,
        /// What Git asks the server to run, such as `git-upload-pack 'me/app.git'`.
        command: String,
        protocol: Option<String>,
    },
    Http {
        method: String,
        /// `host[:port]`
        host: String,
        /// Path and query.
        path: String,
        /// User name in the repository's address.
        user: Option<String>,
        headers: Vec<(String, String)>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_string())
}

fn open(request: &Request) -> io::Result<Stream> {
    let dir = std::env::var_os(DIR_VAR).ok_or_else(|| invalid("no git access in this command"))?;
    Stream::open(&PathBuf::from(dir), &serde_json::to_vec(request)?)
}

/// Runs the Git helper named by the program's arguments, if any, and ends the process.
pub fn run_if_requested() {
    let mut args = std::env::args().skip(1);
    let r = match args.next().as_deref() {
        Some(SSH_ARG) => ssh(&args.collect::<Vec<_>>()),
        Some(HTTPS_ARG) => https(&args.collect::<Vec<_>>()),
        _ => return,
    };
    std::process::exit(r.unwrap_or_else(|e| {
        eprintln!("mtrxAI: {e}");
        128
    }));
}

fn ssh_request(args: &[String]) -> io::Result<Request> {
    let (mut port, mut rest) = (None, args.iter());
    let destination = loop {
        match rest.next().ok_or_else(|| invalid("no host"))?.as_str() {
            "-p" => port = Some(rest.next().and_then(|p| p.parse().ok()).ok_or_else(|| invalid("bad port"))?),
            "-o" => {
                rest.next();
            }
            "-4" | "-6" => {}
            o if o.starts_with('-') => return Err(invalid("unsupported ssh option")),
            host => break host.to_string(),
        }
    };
    let command = rest.cloned().collect::<Vec<_>>().join(" ");
    Ok(Request::Ssh { destination, port, command, protocol: std::env::var("GIT_PROTOCOL").ok() })
}

fn ssh(args: &[String]) -> io::Result<i32> {
    let mut down = open(&ssh_request(args)?)?;
    let mut up = down.clone();
    std::thread::spawn(move || {
        let (mut stdin, mut buf) = (io::stdin().lock(), vec![0; tunnel::MAX_DATA]);
        while let Ok(n @ 1..) = stdin.read(&mut buf) {
            if up.send(tunnel::DATA, &buf[..n]).is_err() {
                return;
            }
        }
        let _ = up.send(tunnel::END, &[]);
    });
    let mut stdout = io::stdout().lock();
    loop {
        match down.recv()? {
            (tunnel::DATA, d) => {
                stdout.write_all(&d)?;
                stdout.flush()?;
            }
            (tunnel::ERR, d) => io::stderr().write_all(&d)?,
            (tunnel::EXIT, d) => return Ok(String::from_utf8_lossy(&d).parse().unwrap_or(1)),
            _ => {}
        }
    }
}

/// `user[:password]`, `host[:port]` and path of `https://…`.
fn split_url(url: &str) -> io::Result<(Option<&str>, &str, &str)> {
    let rest = url.strip_prefix("https://").ok_or_else(|| invalid("not an https address"))?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    Ok(match authority.rsplit_once('@') {
        Some((user, host)) => (Some(user), host, path),
        None => (None, authority, path),
    })
}

fn https(args: &[String]) -> io::Result<i32> {
    let [remote, url] = args else {
        return Err(invalid("usage: git-remote-mtrxai <remote> <address>"));
    };
    let (login, host, path) = split_url(url)?;
    let login = login.map(str::to_string);
    let listener = TcpListener::bind("127.0.0.1:0")?;
    // The first folder names the server, so that a repository that moved to another one is followed.
    let local = format!("http://{}/{host}/{path}", listener.local_addr()?);
    std::thread::spawn(move || {
        for c in listener.incoming().flatten() {
            let login = login.clone();
            std::thread::spawn(move || {
                if let Err(e) = serve(c, login.as_deref()) {
                    eprintln!("mtrxAI: {e}");
                }
            });
        }
    });
    let status = std::process::Command::new("git")
        .args(["-c", "http.proxy=", "-c", "http.extraHeader=", "-c", "credential.helper=", "remote-http", remote, &local])
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
        .status()?;
    Ok(status.code().unwrap_or(1))
}

/// Body of an HTTP request.
enum Body<R: BufRead> {
    Length(io::Take<R>),
    Chunked { r: R, left: u64, done: bool },
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Body::Length(r) => r.read(buf),
            Body::Chunked { done: true, .. } => Ok(0),
            Body::Chunked { r, left, done } => {
                if *left == 0 {
                    let mut line = String::new();
                    r.read_line(&mut line)?;
                    let size = line.trim().split(';').next().unwrap_or("");
                    *left = u64::from_str_radix(size, 16).map_err(|_| invalid("bad chunk"))?;
                    if *left == 0 {
                        *done = true;
                        r.read_line(&mut line)?;
                        return Ok(0);
                    }
                }
                let want = buf.len().min(*left as usize);
                let n = r.read(&mut buf[..want])?;
                *left -= n as u64;
                if *left == 0 {
                    r.read_line(&mut String::new())?;
                }
                Ok(n)
            }
        }
    }
}

/// One request of Git's HTTP helper.
fn serve(c: TcpStream, login: Option<&str>) -> io::Result<()> {
    let mut out = c.try_clone()?;
    let mut r = BufReader::new(c);
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let header = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let (host, path) = target.trim_start_matches('/').split_once('/').ok_or_else(|| invalid("bad address"))?;
    let mut send: Vec<(String, String)> = headers.iter().filter(|(k, _)| UP_HEADERS.contains(&k.as_str())).cloned().collect();
    let mut user = login.map(|l| l.split(':').next().unwrap_or("").to_string());
    if let Some(l) = login.filter(|l| l.contains(':')) {
        // A password written in the address is the command's own.
        send.push(("authorization".into(), format!("Basic {}", base64(unescape(l).as_bytes()))));
        user = None;
    }
    let mut body = if header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        Body::Chunked { r: &mut r, left: 0, done: false }
    } else {
        Body::Length((&mut r).take(header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0)))
    };
    let request = Request::Http { method, host: host.into(), path: format!("/{path}"), user, headers: send };
    let mut stream = open(&request)?;
    if header("expect").is_some() {
        out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let mut buf = vec![0; tunnel::MAX_DATA];
    loop {
        match body.read(&mut buf)? {
            0 => break,
            n => stream.send(tunnel::DATA, &buf[..n])?,
        }
    }
    stream.send(tunnel::END, &[])?;
    let mut started = false;
    loop {
        match stream.recv()? {
            (tunnel::HEAD, d) => {
                let head: Head = serde_json::from_slice(&d)?;
                let mut text = format!("HTTP/1.1 {} Answer\r\n", head.status);
                for (k, v) in &head.headers {
                    let v = if k == "location" { v.replacen("https://", "/", 1) } else { v.clone() };
                    text.push_str(&format!("{k}: {v}\r\n"));
                }
                text.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
                out.write_all(text.as_bytes())?;
                started = true;
            }
            (tunnel::DATA, d) if started && !d.is_empty() => {
                out.write_all(format!("{:x}\r\n", d.len()).as_bytes())?;
                out.write_all(&d)?;
                out.write_all(b"\r\n")?;
            }
            (tunnel::ERR, d) => io::stderr().write_all(&d)?,
            (tunnel::EXIT, d) => {
                // Without the last chunk Git knows that the answer is incomplete.
                if d == b"0" && started {
                    out.write_all(b"0\r\n\r\n")?;
                }
                return Ok(());
            }
            _ => {}
        }
    }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex) {
            (b'%', Some(h)) => {
                out.push(h);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_what_git_passes_to_ssh() {
        let got = ssh_request(&args(&["-o", "SendEnv=GIT_PROTOCOL", "-p", "2222", "git@host", "git-upload-pack 'a/b.git'"])).unwrap();
        let Request::Ssh { destination, port, command, .. } = got else { panic!() };
        assert_eq!((destination.as_str(), port, command.as_str()), ("git@host", Some(2222), "git-upload-pack 'a/b.git'"));
        assert!(ssh_request(&args(&["-F", "x", "host", "c"])).is_err());
    }

    #[test]
    fn splits_addresses() {
        assert_eq!(split_url("https://github.com/a/b.git").unwrap(), (None, "github.com", "a/b.git"));
        assert_eq!(split_url("https://me:p%40ss@host:8443/a").unwrap(), (Some("me:p%40ss"), "host:8443", "a"));
        assert!(split_url("http://host/a").is_err());
        assert_eq!(unescape("me:p%40ss"), "me:p@ss");
        assert_eq!((base64(b"me:p@ss").as_str(), base64(b"a").as_str(), base64(b"ab").as_str()), ("bWU6cEBzcw==", "YQ==", "YWI="));
    }

    #[test]
    fn reads_chunked_bodies() {
        let mut out = Vec::new();
        Body::Chunked { r: &b"3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n"[..], left: 0, done: false }.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcde");
    }
}
