//! Who this peer accepts in a cluster or swarm.
//!
//! A network can require attestation: its `required_attestation_flags` then decide, and the
//! user's own setting cannot loosen them. A network without a requirement leaves the choice to
//! `allow_unattested_peers`, which is off unless the user turns it on.
//!
//! A cluster gets its requirement from the lobby. A swarm has no lobby record, so the
//! requirement is part of the swarm token (`att3.<secret>`): everything in a swarm (topics,
//! authentication, encryption) is derived from the whole token, so changing the requirement
//! leads to a different swarm.

use crate::client_config::{find_cluster, find_swarm, ClientConfig, SwarmMembership};
use crate::sealed_cell::{SealPolicy, SealedCellAdvert};
use mtrxai_attestation::{has_required_flags, ATTESTATION_LLM_SERVER, ATTESTATION_MTRXAI_BUILD};

/// Bits a user can require: an official mtrxAI build, and an attested inference cell (icell).
pub const SETTABLE_FLAGS: u64 = ATTESTATION_MTRXAI_BUILD | ATTESTATION_LLM_SERVER;

const TOKEN_PREFIX: &str = "att";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// What the network requires.
    pub required: u64,
    /// The user's own setting; only counts where the network does not require attested peers.
    pub allow_unattested: bool,
}

impl Rules {
    fn needed_peer_flags(self) -> u64 {
        let network = self.required & !ATTESTATION_LLM_SERVER;
        if self.allow_unattested {
            network
        } else {
            network | ATTESTATION_MTRXAI_BUILD
        }
    }

    /// Whether this network accepts only peers that proved their build.
    pub fn needs_attested_peers(self) -> bool {
        self.needed_peer_flags() != 0
    }

    pub fn accepts_peer(self, peer_flags: u64) -> bool {
        has_required_flags(peer_flags, self.needed_peer_flags())
    }

    pub fn needs_attested_cell(self) -> bool {
        self.required & ATTESTATION_LLM_SERVER != 0
    }

    /// Whether `advert` can serve here. Only TPM evidence can be verified by consumers.
    pub fn accepts_cell(self, advert: Option<&SealedCellAdvert>) -> bool {
        !self.needs_attested_cell()
            || advert.is_some_and(|a| {
                a.e2ee.attest_path.is_some()
                    && a.attestation
                        .as_ref()
                        .is_some_and(|e| e.provider == mtrxai_tpm::PROVIDER)
            })
    }

    /// The sealing policy for requests in this network: its requirement wins over
    /// `MTRXAI_SEALED_INFERENCE`.
    pub fn seal_policy(self) -> SealPolicy {
        if self.needs_attested_cell() {
            SealPolicy::Attested
        } else {
            crate::sealed_cell::policy()
        }
    }
}

pub fn cluster_rules(cfg: &ClientConfig, cluster_id: &str) -> Rules {
    Rules {
        required: find_cluster(cfg, cluster_id)
            .and_then(|c| c.required_attestation_flags)
            .unwrap_or(0),
        allow_unattested: cfg.allow_unattested_peers,
    }
}

pub fn swarm_rules(cfg: &ClientConfig, swarm_id: &str) -> Rules {
    Rules {
        required: find_swarm(cfg, swarm_id).map_or(0, swarm_required_flags),
        allow_unattested: cfg.allow_unattested_peers,
    }
}

/// The requirement in the token, plus any stricter one in the local configuration.
pub fn swarm_required_flags(swarm: &SwarmMembership) -> u64 {
    flags_in_token(&swarm.p2p_token) | swarm.required_attestation_flags.unwrap_or(0)
}

/// Requirement carried by a swarm token; 0 for tokens without one.
pub fn flags_in_token(token: &str) -> u64 {
    token
        .strip_prefix(TOKEN_PREFIX)
        .and_then(|rest| rest.split_once('.'))
        .and_then(|(flags, _)| flags.parse().ok())
        .unwrap_or(0)
}

/// Put a requirement in a swarm token.
pub fn token_with_flags(secret: &str, flags: u64) -> String {
    let flags = flags | flags_in_token(secret);
    let secret = if flags_in_token(secret) == 0 {
        secret
    } else {
        secret.split_once('.').map_or(secret, |(_, s)| s)
    };
    if flags == 0 {
        secret.to_string()
    } else {
        format!("{TOKEN_PREFIX}{flags}.{secret}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(required: u64, allow_unattested: bool) -> Rules {
        Rules {
            required,
            allow_unattested,
        }
    }

    #[test]
    fn the_network_wins_over_the_personal_setting() {
        for allow in [false, true] {
            assert!(!rules(1, allow).accepts_peer(0));
            assert!(rules(1, allow).accepts_peer(1));
        }
        // No requirement: the user decides, strict unless they opted out.
        assert!(!rules(0, false).accepts_peer(0));
        assert!(rules(0, false).accepts_peer(1));
        assert!(rules(0, true).accepts_peer(0));
        assert!(!rules(0, true).needs_attested_peers());
    }

    #[test]
    fn a_required_cell_is_not_a_peer_flag() {
        assert!(rules(3, true).accepts_peer(1));
        assert!(!rules(3, true).accepts_cell(None));
        assert!(rules(1, true).accepts_cell(None));
        assert_eq!(rules(3, true).seal_policy(), SealPolicy::Attested);
    }

    #[test]
    fn swarm_tokens_carry_the_requirement() {
        let token = token_with_flags("secret", 3);
        assert_eq!(token, "att3.secret");
        assert_eq!(flags_in_token(&token), 3);
        assert_eq!(token_with_flags(&token, 0), token);
        assert_eq!(token_with_flags("att1.secret", 2), token);
        assert_eq!(token_with_flags("secret", 0), "secret");
        for plain in ["", "att", "attic.x", "3.x", "b1f0c9de-0000"] {
            assert_eq!(flags_in_token(plain), 0, "{plain}");
        }
    }
}
