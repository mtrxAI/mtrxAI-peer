//! Keeps the computer from suspending by itself while a [`SleepLock`] is held. The screen may still
//! turn off and lock, and putting the computer to sleep by hand (or closing the lid) still works.
//!
//! - Windows: a power request (listed by `powercfg /requests`).
//! - macOS: the system's `caffeinate`, which also ends if this process dies.
//! - Linux: the desktop's own inhibitor (GNOME and relatives, KDE, Xfce) or systemd-logind, both
//!   released by the system when our D-Bus connection closes.

/// Held for as long as the computer must stay awake; dropping it lets the computer sleep again.
pub struct SleepLock(#[allow(dead_code)] os::Lock);

/// Whether this kind of device can be kept awake at all (phones manage sleep themselves).
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos", target_os = "linux"));

impl SleepLock {
    pub async fn acquire(reason: &str) -> Result<Self, String> {
        os::acquire(reason).await.map(Self)
    }

    /// False once the system dropped the lock on its own; acquire a new one.
    pub fn is_held(&mut self) -> bool {
        self.0.is_held()
    }
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Power::{
        PowerClearRequest, PowerCreateRequest, PowerRequestExecutionRequired, PowerRequestSystemRequired, PowerSetRequest,
        POWER_REQUEST_TYPE,
    };
    use windows_sys::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
    use windows_sys::Win32::System::Threading::{
        POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
    };

    /// System: no sleep after inactivity. Execution: keep running once the screen is off on
    /// Modern Standby computers.
    const REQUESTS: [POWER_REQUEST_TYPE; 2] = [PowerRequestSystemRequired, PowerRequestExecutionRequired];

    pub struct Lock(HANDLE);

    // SAFETY: a power request handle belongs to the process and may be used from any thread.
    unsafe impl Send for Lock {}
    unsafe impl Sync for Lock {}

    impl Lock {
        pub fn is_held(&mut self) -> bool {
            true
        }
    }

    impl Drop for Lock {
        fn drop(&mut self) {
            // SAFETY: the handle was created by `acquire` and is closed only here.
            unsafe {
                for r in REQUESTS {
                    PowerClearRequest(self.0, r);
                }
                CloseHandle(self.0);
            }
        }
    }

    pub async fn acquire(reason: &str) -> Result<Lock, String> {
        let mut text: Vec<u16> = reason.encode_utf16().chain([0]).collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: text.as_mut_ptr() },
        };
        // SAFETY: `context` and `text` outlive the call, which copies them.
        let handle = unsafe { PowerCreateRequest(&context) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(format!("Windows refused the power request: {}", std::io::Error::last_os_error()));
        }
        let lock = Lock(handle);
        // SAFETY: `handle` is a valid power request.
        if unsafe { PowerSetRequest(handle, PowerRequestSystemRequired) } == 0 {
            return Err(format!("Windows refused the power request: {}", std::io::Error::last_os_error()));
        }
        // Not essential: only Modern Standby computers need it.
        unsafe { PowerSetRequest(handle, PowerRequestExecutionRequired) };
        Ok(lock)
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::process::Stdio;

    pub struct Lock(tokio::process::Child);

    impl Lock {
        pub fn is_held(&mut self) -> bool {
            matches!(self.0.try_wait(), Ok(None))
        }
    }

    pub async fn acquire(_reason: &str) -> Result<Lock, String> {
        // -i: no idle sleep; -w: end together with this process, however it ends.
        tokio::process::Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map(Lock)
            .map_err(|e| format!("caffeinate did not start: {e}"))
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::time::Duration;
    use zbus::zvariant::OwnedFd;
    use zbus::Connection;

    const APP: &str = "mtrxAI";
    const TIMEOUT: Duration = Duration::from_secs(5);
    /// `GSM_INHIBITOR_FLAG_SUSPEND`: no automatic suspend, while the screen may still turn off.
    const GNOME_SUSPEND: u32 = 4;

    pub enum Lock {
        /// The desktop releases the inhibitor when this connection closes.
        Desktop(Connection),
        /// logind releases it when the descriptor closes.
        Logind(#[allow(dead_code)] OwnedFd),
    }

    impl Lock {
        pub fn is_held(&mut self) -> bool {
            match self {
                // Gone after a logout, for instance.
                Lock::Desktop(c) => !c.is_closed(),
                Lock::Logind(_) => true,
            }
        }
    }

    pub async fn acquire(reason: &str) -> Result<Lock, String> {
        // The desktop first: its inhibitor stops only the automatic suspend. logind's "sleep" lock
        // also refuses a suspend asked for by hand, so it is for systems without a desktop service.
        if let Ok(Ok(c)) = tokio::time::timeout(TIMEOUT, desktop(reason)).await {
            return Ok(Lock::Desktop(c));
        }
        match tokio::time::timeout(TIMEOUT, logind(reason)).await {
            Ok(Ok(fd)) => Ok(Lock::Logind(fd)),
            Ok(Err(e)) => Err(format!("no desktop session or systemd-logind to ask ({e})")),
            Err(_) => Err("systemd-logind did not answer".into()),
        }
    }

    async fn desktop(reason: &str) -> zbus::Result<Connection> {
        let bus = Connection::session().await?;
        let gnome = bus
            .call_method(
                Some("org.gnome.SessionManager"),
                "/org/gnome/SessionManager",
                Some("org.gnome.SessionManager"),
                "Inhibit",
                &(APP, 0u32, reason, GNOME_SUSPEND),
            )
            .await;
        if gnome.is_err() {
            // KDE Plasma, Xfce and others.
            bus.call_method(
                Some("org.freedesktop.PowerManagement"),
                "/org/freedesktop/PowerManagement/Inhibit",
                Some("org.freedesktop.PowerManagement.Inhibit"),
                "Inhibit",
                &(APP, reason),
            )
            .await?;
        }
        Ok(bus)
    }

    async fn logind(reason: &str) -> zbus::Result<OwnedFd> {
        let bus = Connection::system().await?;
        let ask = |what: &'static str| {
            let bus = bus.clone();
            async move {
                bus.call_method(
                    Some("org.freedesktop.login1"),
                    "/org/freedesktop/login1",
                    Some("org.freedesktop.login1.Manager"),
                    "Inhibit",
                    &(what, APP, reason, "block"),
                )
                .await?
                .body()
                .deserialize::<OwnedFd>()
            }
        };
        match ask("sleep:idle").await {
            Ok(fd) => Ok(fd),
            // Without a login session only "idle" is allowed; it covers logind's own idle suspend.
            Err(_) => ask("idle").await,
        }
    }
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod os {
    pub struct Lock;

    impl Lock {
        pub fn is_held(&mut self) -> bool {
            false
        }
    }

    pub async fn acquire(_reason: &str) -> Result<Lock, String> {
        Err("not available on this device".into())
    }
}
