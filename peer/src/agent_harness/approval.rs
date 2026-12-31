//! Who may answer an agent's approval request, and how the answer is checked.
//!
//! An answer from a paired device has already passed [`super::remote::handle_control`]: signed with
//! the device's secret, sent from the link identity bound at pairing, fresh, and not seen before.
//! On top of that it must
//!
//! - carry the one-time code (`challenge`) of the very request the user saw, so that it can never
//!   settle another one (call ids are chosen by the model and may repeat);
//! - for changes that reach beyond the session (`owner_only`), carry the approval PIN the owner set
//!   for that device on this computer. A stolen phone, a copied pairing secret or a program on the
//!   phone is then not enough. The PIN is stored only here, as a salted hash, and is blocked after
//!   [`MAX_PIN_FAILURES`] wrong tries until the owner sets it again.

use super::config::{ApprovalMode, PairedDevice};
use super::session::{Decision, PendingApproval};
use super::AgentHarness;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub const MIN_PIN_CHARS: usize = 6;
const MAX_PIN_CHARS: usize = 64;
pub const MAX_PIN_FAILURES: u32 = 5;
const PIN_ROUNDS: u32 = 210_000;

/// An approval PIN as stored in the settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ApprovalPin {
    salt: String,
    hash: String,
    /// Too many wrong tries: refused until it is set again.
    #[serde(default)]
    pub locked: bool,
}

impl ApprovalPin {
    pub fn new(pin: &str) -> Result<Self, String> {
        let n = pin.chars().count();
        if !(MIN_PIN_CHARS..=MAX_PIN_CHARS).contains(&n) {
            return Err(format!("the approval PIN must have {MIN_PIN_CHARS} to {MAX_PIN_CHARS} characters"));
        }
        let first = pin.chars().next();
        if pin.chars().all(|c| Some(c) == first) {
            return Err("the approval PIN cannot be one repeated character".into());
        }
        let salt = super::remote::random_secret();
        Ok(Self { hash: hex::encode(derive(pin, &salt)), salt, locked: false })
    }

    fn matches(&self, pin: &str) -> bool {
        let Ok(stored) = hex::decode(&self.hash) else {
            return false;
        };
        // Compare in constant time, through a MAC keyed with the salt.
        let mac = || Hmac::<Sha256>::new_from_slice(self.salt.as_bytes()).expect("hmac key");
        let expected = mac().chain_update(&stored).finalize().into_bytes();
        mac().chain_update(derive(pin, &self.salt)).verify_slice(&expected).is_ok()
    }
}

fn derive(pin: &str, salt: &str) -> [u8; 32] {
    pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(pin.as_bytes(), salt.as_bytes(), PIN_ROUNDS)
}

/// Whether a device may approve `owner_only` changes, as shown in the user interfaces.
pub fn pin_state(device: &PairedDevice) -> &'static str {
    match &device.approval_pin {
        None => "off",
        Some(p) if p.locked => "locked",
        Some(_) => "on",
    }
}

/// Body of `POST …/sessions/:id/approvals/:call_id`.
#[derive(Deserialize)]
pub struct Answer {
    pub approve: bool,
    /// Switch the session to automatic approvals or, for a tool of an MCP server, stop asking for that
    /// server in this session. Never applies to configuration changes.
    #[serde(default)]
    pub always: bool,
    /// `challenge` of the `approval_required` event; required from paired devices.
    #[serde(default)]
    pub challenge: Option<String>,
    /// Approval PIN, for `owner_only` changes approved on a paired device.
    #[serde(default)]
    pub pin: Option<String>,
}

fn check_pending(pending: Option<&PendingApproval>, answer: &Answer, from_device: bool) -> Result<bool, String> {
    let pending = pending.ok_or("no pending approval with that id")?;
    match answer.challenge.as_deref() {
        Some(c) if c == pending.challenge => {}
        Some(_) => return Err("this approval belongs to another request; look at the current one".into()),
        None if from_device => {
            return Err("this approval does not say which request it is for; update the app on the device".into())
        }
        None => {}
    }
    Ok(pending.change.as_ref().is_some_and(|c| c.owner_only))
}

impl AgentHarness {
    /// Answer a pending approval. `device`: the verified paired device it comes from, `None` for
    /// this computer's own user interface.
    pub async fn resolve_approval(
        &self,
        id: &str,
        call_id: &str,
        answer: Answer,
        device: Option<&str>,
    ) -> Result<(), String> {
        let session = self.get(id).await.ok_or("session not found")?;
        let owner_only = check_pending(session.approvals.lock().await.get(call_id), &answer, device.is_some())?;
        let by = match device {
            Some(d) if answer.approve && owner_only => {
                Some(self.check_pin(d, answer.pin.as_deref().unwrap_or("")).await?)
            }
            Some(d) => Some(self.paired_device(d).await?.name),
            None => None,
        };
        // The lock was not held while the PIN was checked: make sure it is still the same request.
        let mut approvals = session.approvals.lock().await;
        check_pending(approvals.get(call_id), &answer, device.is_some())?;
        let pending = approvals.remove(call_id).ok_or("no pending approval with that id")?;
        drop(approvals);
        if answer.always && answer.approve && pending.change.is_none() {
            match &pending.mcp_server {
                Some(s) => {
                    session.allowed_mcp.lock().await.insert(s.clone());
                }
                None => session.data.lock().await.meta.approval_mode = ApprovalMode::Auto,
            }
        }
        tracing::info!(session = id, call_id, approved = answer.approve, device, "agent approval answered");
        let _ = pending.tx.send(Decision { approved: answer.approve, by_device: by });
        Ok(())
    }

    async fn paired_device(&self, id: &str) -> Result<PairedDevice, String> {
        let cfg = self.config.read().await;
        cfg.paired_devices
            .iter()
            .find(|d| d.device_id == id)
            .cloned()
            .ok_or_else(|| "device is not paired with this peer".into())
    }

    /// Check a device's approval PIN; returns the device's name. One check at a time, so that
    /// parallel tries cannot get past the limit.
    async fn check_pin(&self, device_id: &str, pin: &str) -> Result<String, String> {
        const LOCKED: &str = "too many wrong PINs: set a new approval PIN on the computer, in Agents, Devices";
        let mut failures = self.pin_failures.lock().await;
        let device = self.paired_device(device_id).await?;
        let Some(stored) = device.approval_pin else {
            return Err(
                "this device may not approve this change: set an approval PIN for it on the computer, in Agents, Devices"
                    .into(),
            );
        };
        let failed = failures.get(device_id).copied().unwrap_or(0);
        if stored.locked || failed >= MAX_PIN_FAILURES {
            return Err(LOCKED.into());
        }
        if pin.is_empty() {
            return Err("this change needs the approval PIN of this device".into());
        }
        // Counted before the answer is known, so a call dropped half way counts too.
        failures.insert(device_id.to_string(), failed + 1);
        let candidate = pin.to_string();
        let ok = tokio::task::spawn_blocking(move || stored.matches(&candidate)).await.unwrap_or(false);
        if ok {
            failures.remove(device_id);
            return Ok(device.name);
        }
        let left = MAX_PIN_FAILURES - failed - 1;
        if left > 0 {
            return Err(format!("wrong approval PIN, {left} tries left"));
        }
        let mut cfg = self.config.read().await.clone();
        if let Some(p) = cfg
            .paired_devices
            .iter_mut()
            .find(|d| d.device_id == device_id)
            .and_then(|d| d.approval_pin.as_mut())
        {
            p.locked = true;
        }
        if let Err(e) = self.save_config(cfg).await {
            tracing::warn!("could not store the blocked approval PIN: {e}");
        }
        Err(LOCKED.into())
    }

    /// Set (`Some`) or remove the approval PIN of a paired device. Only for this computer's user.
    pub async fn set_approval_pin(&self, device_id: &str, pin: Option<String>) -> Result<(), String> {
        let stored = match pin {
            Some(p) => Some(
                tokio::task::spawn_blocking(move || ApprovalPin::new(&p)).await.map_err(|e| e.to_string())??,
            ),
            None => None,
        };
        let mut failures = self.pin_failures.lock().await;
        let mut cfg = self.config.read().await.clone();
        cfg.paired_devices
            .iter_mut()
            .find(|d| d.device_id == device_id)
            .ok_or("device not found")?
            .approval_pin = stored;
        self.save_config(cfg).await?;
        failures.remove(device_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_salted_and_checked() {
        for weak in ["", "12345", "111111"] {
            assert!(ApprovalPin::new(weak).is_err(), "{weak}");
        }
        let (a, b) = (ApprovalPin::new("482913").unwrap(), ApprovalPin::new("482913").unwrap());
        assert_ne!(a.hash, b.hash);
        assert!(a.matches("482913") && !a.matches("482914") && !a.matches(""));
        assert!(!serde_json::to_string(&a).unwrap().contains("482913"));
    }
}
