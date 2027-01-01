//! The OS adapters for time and sleep. Checked by hand on a Mac, not by tests.

use std::any::Any;
use std::time::Instant;

use super::{Clock, KeepAwake};

#[derive(Clone, Copy)]
pub struct SystemClock {
    origin: Instant,
    total_origin: f64,
}

impl SystemClock {
    #[allow(clippy::new_without_default)] // A default would hide that it reads the clock.
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            total_origin: including_sleep().unwrap_or(0.0),
        }
    }
}

impl Clock for SystemClock {
    // On macOS, `Instant` stands still while the computer sleeps.
    fn awake(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }

    fn total(&self) -> f64 {
        including_sleep().map_or_else(|| self.awake(), |now| now - self.total_origin)
    }
}

#[cfg(target_os = "macos")]
fn including_sleep() -> Option<f64> {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec for the call to write to. On macOS,
    // CLOCK_MONOTONIC goes on while the computer sleeps.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    (result == 0).then_some(now.tv_sec as f64 + now.tv_nsec as f64 * 1e-9)
}

#[cfg(not(target_os = "macos"))]
fn including_sleep() -> Option<f64> {
    None
}

/// Keeps the computer from idle sleep and the app from App Nap.
#[derive(Clone, Copy, Default)]
pub struct AppNapGuard;

impl KeepAwake for AppNapGuard {
    #[cfg(target_os = "macos")]
    fn hold(&self) -> Box<dyn Any> {
        use objc2::rc::Retained;
        use objc2::runtime::{NSObjectProtocol, ProtocolObject};
        use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

        struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);

        impl Drop for Activity {
            fn drop(&mut self) {
                // SAFETY: the object is the one `beginActivityWithOptions` returned,
                // and it is ended only here.
                unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
            }
        }

        Box::new(Activity(
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated,
                &NSString::from_str("Recording a meeting"),
            ),
        ))
    }

    #[cfg(not(target_os = "macos"))]
    fn hold(&self) -> Box<dyn Any> {
        Box::new(())
    }
}
