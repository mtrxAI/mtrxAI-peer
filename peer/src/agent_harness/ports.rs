//! Ports of an agent session: what a program started by the agent, such as a web server, offers to
//! this computer. Containers publish them on the loopback address, so other devices on the network
//! cannot connect. Sessions on the computer share its network: there the list tells the agent which
//! ports to use.

use super::config::AgentHarnessConfig;
use super::runtime::ExecutionMode;
use super::session::SessionMeta;
use super::AgentHarness;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::str::FromStr;

const MAX_PORTS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Tcp,
    Udp,
}

/// One port, written like Docker's `-p`: `3000`, `8080:3000` (computer:sandbox) or `5353/udp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PortSpec {
    /// Port on this computer.
    pub host: u16,
    /// Port the program listens on inside the container.
    pub container: u16,
    pub protocol: Protocol,
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if *self == Protocol::Tcp { "tcp" } else { "udp" })
    }
}

impl fmt::Display for PortSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}/{}", self.host, self.container, self.protocol)
    }
}

impl From<PortSpec> for String {
    fn from(p: PortSpec) -> String {
        p.to_string()
    }
}

impl TryFrom<String> for PortSpec {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.parse()
    }
}

impl FromStr for PortSpec {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let invalid = || format!("invalid port '{s}': use 3000, 8080:3000 (computer:sandbox) or 5353/udp, from 1 to 65535");
        let (ports, protocol) = match s.trim().split_once('/') {
            None => (s.trim(), Protocol::Tcp),
            Some((p, proto)) if proto.eq_ignore_ascii_case("tcp") => (p, Protocol::Tcp),
            Some((p, proto)) if proto.eq_ignore_ascii_case("udp") => (p, Protocol::Udp),
            Some(_) => return Err(invalid()),
        };
        let number = |n: &str| n.trim().parse::<u16>().ok().filter(|n| *n > 0).ok_or_else(invalid);
        let (host, container) = ports.split_once(':').unwrap_or((ports, ports));
        Ok(Self { host: number(host)?, container: number(container)?, protocol })
    }
}

impl PortSpec {
    /// Value of `<cli> run -p`.
    pub fn publish_arg(&self) -> String {
        format!("127.0.0.1:{self}")
    }

    /// Whether a program on this computer already has the port. Other failures, such as a port only
    /// administrators may open, are left to the container engine.
    fn in_use(&self) -> bool {
        let addr = (Ipv4Addr::LOCALHOST, self.host);
        let bound = match self.protocol {
            Protocol::Tcp => std::net::TcpListener::bind(addr).map(|_| ()),
            Protocol::Udp => std::net::UdpSocket::bind(addr).map(|_| ()),
        };
        bound.is_err_and(|e| e.kind() == ErrorKind::AddrInUse)
    }
}

/// `list` as shown to the user and the agent.
pub fn show(list: &[PortSpec], host: bool) -> String {
    let one = |p: &PortSpec| match p.protocol {
        _ if !host && p.host != p.container => p.to_string(),
        proto => format!("{}/{proto}", p.host),
    };
    list.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// What the system prompt says about the session's ports.
pub fn prompt(list: &[PortSpec], host: bool) -> String {
    if list.is_empty() {
        return String::new();
    }
    let mut p = String::from("\nPorts the user can open on the computer:\n");
    for port in list {
        let PortSpec { host: outside, container, protocol } = port;
        p.push_str(&match (host, protocol) {
            (true, Protocol::Tcp) => format!("- listen on 127.0.0.1:{outside}: the user opens localhost:{outside}\n"),
            (true, Protocol::Udp) => format!("- listen on 127.0.0.1:{outside} (UDP)\n"),
            (false, Protocol::Tcp) => format!("- listen on 0.0.0.0:{container} (not 127.0.0.1): the user opens localhost:{outside}\n"),
            (false, Protocol::Udp) => format!("- listen on 0.0.0.0:{container} (UDP, not 127.0.0.1): the user reaches it on localhost:{outside}\n"),
        });
    }
    p.push_str(&format!(
        "Use these ports for servers the user should try. Start them in the background with their output in a file \
(nohup <command> > {}/server.log 2>&1 &), check that they answer, and tell the user the address on the computer.",
        // The working directory of a container without folders is not always writable.
        if host { "$TMPDIR" } else { "/tmp" }
    ));
    if host {
        p.push_str(
            " While this computer is protected you cannot stop a program an earlier command started: prefer servers that reload \
changed files, and ask the user to stop one that must go.",
        );
    }
    p
}

impl AgentHarness {
    /// Whether a session may have its ports. `cfg` is that of the session (see `for_session`), `old`
    /// the ports it has already.
    pub(super) async fn check_ports(&self, cfg: &AgentHarnessConfig, new: &SessionMeta, old: &[PortSpec]) -> Result<(), String> {
        if new.ports.is_empty() {
            return Ok(());
        }
        if !super::runtime::containers_supported() {
            return Err("ports cannot be opened on this device".into());
        }
        if new.ports.len() > MAX_PORTS {
            return Err(format!("at most {MAX_PORTS} ports per session"));
        }
        for (i, p) in new.ports.iter().enumerate() {
            if new.ports[..i].iter().any(|o| o.host == p.host && o.protocol == p.protocol) {
                return Err(format!("port {}/{} is listed twice", p.host, p.protocol));
            }
            if p.protocol == Protocol::Tcp && p.host == self.state.proxy_port {
                return Err(format!("port {} is the one of mtrxAI itself: choose another", p.host));
            }
        }
        if new.execution == ExecutionMode::Host {
            return match super::host_protection(cfg) {
                Some(Ok(s)) if !s.listen => Err(format!(
                    "agents protected by {} cannot open ports on this computer: use a container session for that",
                    s.name
                )),
                _ => Ok(()),
            };
        }
        if new.network == "none" {
            return Err("ports need a session with network access".into());
        }
        for p in new.ports.iter().filter(|p| !old.iter().any(|o| o.host == p.host && o.protocol == p.protocol)) {
            if p.in_use() {
                let other = self.list_sessions().await.into_iter().find(|s| {
                    s.id != new.id && s.container != new.container && s.execution == ExecutionMode::Container && s.ports.iter().any(|o| o.host == p.host && o.protocol == p.protocol)
                });
                let by = other.map_or("another program".into(), |s| format!("the session '{}'", s.title));
                return Err(format!("port {}/{} of this computer is already used by {by}: choose another", p.host, p.protocol));
            }
        }
        Ok(())
    }

    /// Replace the ports of a session and of those that share its container. The container starts again, with its files. Refused while the
    /// agent works, whose programs would be stopped.
    pub async fn set_ports(&self, id: &str, ports: Vec<PortSpec>) -> Result<SessionMeta, String> {
        let session = self.get(id).await.ok_or("session not found")?;
        // Held to the end, so that no message starts the agent meanwhile.
        let task = session.task.lock().await;
        if task.as_ref().is_some_and(|t| !t.is_finished()) {
            return Err("the agent is working: stop it first".into());
        }
        let old = session.meta().await;
        let new = SessionMeta { ports, ..old.clone() };
        let cfg = super::for_session(self.config.read().await.clone(), old.unprotected);
        self.check_ports(&cfg, &new, &old.ports).await?;
        self.apply_session(&session, &old, &new).await?;
        Ok(session.meta().await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_written_like_docker() {
        let shown = |s: &str| s.parse::<PortSpec>().map(|p| p.to_string());
        assert_eq!(shown("3000").unwrap(), "3000:3000/tcp");
        assert_eq!(shown(" 8080:3000 ").unwrap(), "8080:3000/tcp");
        assert_eq!(shown("5353/UDP").unwrap(), "5353:5353/udp");
        for bad in ["", "0", "65536", "80/sctp", "a", "1:2:3", "0.0.0.0:80:80", "8000-8010", "-1", ":80"] {
            assert!(shown(bad).is_err(), "{bad}");
        }
        let p: PortSpec = serde_json::from_str("\"8080:3000/udp\"").unwrap();
        assert_eq!(p.publish_arg(), "127.0.0.1:8080:3000/udp");
        assert_eq!(serde_json::to_string(&p).unwrap(), "\"8080:3000/udp\"");
        assert_eq!((show(&[p], false), show(&[p], true)), ("8080:3000/udp".into(), "8080/udp".into()));
    }

    #[test]
    fn a_port_in_use_is_noticed() {
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        let p = PortSpec { host: port, container: port, protocol: Protocol::Tcp };
        assert!(p.in_use());
        drop(tcp);
        assert!(!p.in_use());
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = udp.local_addr().unwrap().port();
        assert!(PortSpec { host: port, container: port, protocol: Protocol::Udp }.in_use());
    }
}
