//! DNS resolver settings for the libp2p transports (device link, P2P node).
//!
//! libp2p's `with_dns()` reads the system configuration (`/etc/resolv.conf` on Unix) and fails
//! when it is missing. Android has no `/etc/resolv.conf`, so on phones every libp2p node died at
//! start-up (the device link reported "device link is not running"). Use the system settings
//! when they can be read, otherwise fall back to public resolvers.

use libp2p::dns::{ResolverConfig, ResolverOpts};

/// The resolver to give to `SwarmBuilder::with_dns_config`, and whether it is the fallback.
pub fn resolver() -> (ResolverConfig, ResolverOpts, bool) {
    match system() {
        Ok((cfg, opts)) if !cfg.name_servers().is_empty() => (cfg, opts, false),
        _ => (ResolverConfig::cloudflare(), ResolverOpts::default(), true),
    }
}

#[cfg(not(target_os = "android"))]
fn system() -> std::io::Result<(ResolverConfig, ResolverOpts)> {
    hickory_resolver::system_conf::read_system_conf().map_err(std::io::Error::other)
}

#[cfg(target_os = "android")]
fn system() -> std::io::Result<(ResolverConfig, ResolverOpts)> {
    Err(std::io::Error::other("Android has no resolv.conf"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn always_has_name_servers() {
        let (cfg, _, _) = super::resolver();
        assert!(!cfg.name_servers().is_empty());
    }
}
