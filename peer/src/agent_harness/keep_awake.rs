//! Keeps this computer from suspending while its agents are needed: while one works, while a paired
//! device is using it, and for as long as the user asked from the device. A suspended computer cannot
//! be reached through the device link, so this has to happen before it falls asleep.

use super::config::now_secs;
use super::session::SessionStatus;
use super::AgentHarness;
use crate::sleep_lock::{SleepLock, SUPPORTED};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// Longest time a single request can keep the computer awake.
pub const MAX_HOLD_MINUTES: u64 = 24 * 60;
const CHECK_EVERY: Duration = Duration::from_secs(15);
/// Pause before asking the system again after it refused.
const RETRY_SECS: u64 = 60;
/// Shown by the system's own tools (`powercfg /requests`, `systemd-inhibit --list`).
const REASON: &str = "Agents are working or a paired phone is using this computer";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum KeepAwakeMode {
    /// While an agent works or a paired device is in use.
    #[default]
    Auto,
    /// Whenever this peer is running, so that a device can start work at any time.
    Always,
    /// Leave it to the computer's own power settings.
    Off,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeepAwakeConfig {
    #[serde(default)]
    pub mode: KeepAwakeMode,
    /// `auto`: how long to stay awake after a paired device was last used.
    #[serde(default = "default_idle_minutes")]
    pub idle_minutes: u64,
}

fn default_idle_minutes() -> u64 {
    120
}

impl Default for KeepAwakeConfig {
    fn default() -> Self {
        Self { mode: KeepAwakeMode::default(), idle_minutes: default_idle_minutes() }
    }
}

/// Why the computer stays awake.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Always,
    /// A session is running or waiting for an approval.
    Agent,
    /// A paired device was used recently.
    Device,
    /// The user asked for it, for a limited time.
    Hold,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub supported: bool,
    pub mode: KeepAwakeMode,
    pub idle_minutes: u64,
    /// The system confirmed that it will not suspend by itself.
    pub awake: bool,
    pub reason: Option<Reason>,
    /// When `reason` ends, if that is known (unix seconds).
    pub until: Option<u64>,
    /// End of the time asked for by the user, if any.
    pub hold_until: Option<u64>,
    /// Why the computer cannot be kept awake although it should be.
    pub error: Option<String>,
}

/// What asked for the computer lately.
#[derive(Debug, Clone, Default)]
struct Demand {
    device_seen: Option<u64>,
    hold_until: Option<u64>,
    /// "Let it sleep" was chosen: a device that is only looking does not count until it does something.
    released: bool,
}

impl Demand {
    fn device_used(&mut self, acts: bool, now: u64) {
        if acts {
            self.released = false;
        }
        if !self.released {
            self.device_seen = Some(now);
        }
    }

    fn hold(&mut self, minutes: u64, now: u64) {
        self.released = minutes == 0;
        if self.released {
            self.device_seen = None;
            self.hold_until = None;
        } else {
            self.hold_until = Some(now + minutes.min(MAX_HOLD_MINUTES) * 60);
        }
    }

    /// Why to stay awake at `now`, and until when.
    fn reason(&self, cfg: &KeepAwakeConfig, agent_busy: bool, now: u64) -> Option<(Reason, Option<u64>)> {
        match cfg.mode {
            KeepAwakeMode::Off => return None,
            KeepAwakeMode::Always => return Some((Reason::Always, None)),
            KeepAwakeMode::Auto => {}
        }
        if agent_busy {
            return Some((Reason::Agent, None));
        }
        let device = self.device_seen.map(|t| (Reason::Device, t + cfg.idle_minutes * 60));
        let hold = self.hold_until.map(|t| (Reason::Hold, t));
        [device, hold]
            .into_iter()
            .flatten()
            .filter(|(_, until)| *until > now)
            .max_by_key(|(_, until)| *until)
            .map(|(r, until)| (r, Some(until)))
    }
}

#[derive(Default)]
struct State {
    demand: Demand,
    lock: Option<SleepLock>,
    /// Last refusal of the system, and when.
    failed: Option<(String, u64)>,
}

#[derive(Default)]
pub struct KeepAwake {
    state: tokio::sync::Mutex<State>,
}

impl AgentHarness {
    /// A verified call of a paired device arrived; `acts` when it does more than read. Returns at
    /// once: the system may take seconds to answer, and the call must not wait for it.
    pub(super) fn keep_awake_for_device(self: &Arc<Self>, acts: bool) {
        let h = self.clone();
        tokio::spawn(async move {
            h.keep_awake.state.lock().await.demand.device_used(acts, now_secs());
            h.update_keep_awake().await;
        });
    }

    /// Stay awake for `minutes` from now, or let the computer sleep when nothing needs it (0).
    pub async fn hold_awake(&self, minutes: u64) -> Result<Status, String> {
        if minutes > 0 && self.config.read().await.keep_awake.mode == KeepAwakeMode::Off {
            return Err("keeping this computer awake is turned off in its Agent settings".into());
        }
        self.keep_awake.state.lock().await.demand.hold(minutes, now_secs());
        Ok(self.update_keep_awake().await)
    }

    async fn agent_busy(&self) -> bool {
        let sessions: Vec<_> = self.sessions.read().await.values().cloned().collect();
        for s in sessions {
            let status = s.data.lock().await.meta.status.clone();
            if matches!(status, SessionStatus::Starting | SessionStatus::Running | SessionStatus::WaitingApproval) {
                return true;
            }
        }
        false
    }

    /// Take or release the system's sleep lock according to what is going on now.
    pub async fn update_keep_awake(&self) -> Status {
        let cfg = self.config.read().await.keep_awake.clone();
        let busy = self.agent_busy().await;
        let now = now_secs();
        let mut st = self.keep_awake.state.lock().await;
        let wanted = if SUPPORTED { st.demand.reason(&cfg, busy, now) } else { None };
        if wanted.is_none() {
            st.lock = None;
            st.failed = None;
        } else if !st.lock.as_mut().is_some_and(SleepLock::is_held) {
            st.lock = None;
            if st.failed.as_ref().is_none_or(|(_, at)| now.saturating_sub(*at) >= RETRY_SECS) {
                match SleepLock::acquire(REASON).await {
                    Ok(l) => {
                        st.lock = Some(l);
                        st.failed = None;
                    }
                    Err(e) => {
                        if st.failed.is_none() {
                            eprintln!("⚠️ This computer may suspend while agents are in use: {e}");
                        }
                        st.failed = Some((e, now));
                    }
                }
            }
        }
        Status {
            supported: SUPPORTED,
            mode: cfg.mode,
            idle_minutes: cfg.idle_minutes,
            awake: st.lock.is_some(),
            reason: wanted.map(|(r, _)| r),
            until: wanted.and_then(|(_, u)| u),
            hold_until: st.demand.hold_until.filter(|u| *u > now),
            error: st.failed.as_ref().map(|(e, _)| e.clone()),
        }
    }
}

/// Background check: agents start and finish, and times run out.
pub fn spawn(h: Arc<AgentHarness>) {
    if !SUPPORTED {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(CHECK_EVERY);
        loop {
            tick.tick().await;
            h.update_keep_awake().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3600;

    fn cfg(mode: KeepAwakeMode) -> KeepAwakeConfig {
        KeepAwakeConfig { mode, ..Default::default() }
    }

    #[test]
    fn auto_follows_agents_devices_and_holds() {
        let auto = cfg(KeepAwakeMode::Auto);
        let mut d = Demand::default();
        assert_eq!(d.reason(&auto, false, 0), None);
        assert_eq!(d.reason(&auto, true, 0), Some((Reason::Agent, None)));

        d.device_used(false, 1000);
        let end = 1000 + 2 * HOUR;
        assert_eq!(d.reason(&auto, false, end - 1), Some((Reason::Device, Some(end))));
        assert_eq!(d.reason(&auto, false, end), None);

        d.hold(8 * 60, 1000);
        assert_eq!(d.reason(&auto, false, end), Some((Reason::Hold, Some(1000 + 8 * HOUR))));
        assert_eq!(d.reason(&auto, false, 1000 + 8 * HOUR), None);
    }

    #[test]
    fn let_it_sleep_lasts_until_the_device_acts() {
        let auto = cfg(KeepAwakeMode::Auto);
        let mut d = Demand::default();
        d.device_used(true, 0);
        d.hold(60, 0);
        d.hold(0, 10);
        assert_eq!(d.reason(&auto, false, 11), None);
        assert_eq!(d.reason(&auto, true, 11), Some((Reason::Agent, None)), "a working agent still counts");
        d.device_used(false, 12);
        assert_eq!(d.reason(&auto, false, 13), None, "an open app that only refreshes does not count");
        d.device_used(true, 14);
        assert!(d.reason(&auto, false, 15).is_some());
    }

    #[test]
    fn always_and_off() {
        let mut d = Demand::default();
        assert_eq!(d.reason(&cfg(KeepAwakeMode::Always), false, 0), Some((Reason::Always, None)));
        d.hold(u64::MAX, 0);
        assert_eq!(d.hold_until, Some(24 * HOUR), "capped");
        assert_eq!(d.reason(&cfg(KeepAwakeMode::Off), true, 0), None);
    }
}
