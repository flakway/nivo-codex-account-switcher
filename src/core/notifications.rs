//! Low-quota threshold tracking and native Win32 tray notifications.
//!
//! Notifications are emitted directly from NIVO Core via `Shell_NotifyIconW`
//! (`NIF_INFO`) without ever launching the UI process, and repeated alerts for
//! the same profile are suppressed until its quota recovers above `threshold`.

use crate::{account::Status, platform::windows, store::Profile};
use std::collections::HashSet;
use windows_sys::Win32::Foundation::HWND;

/// A threshold crossing that should trigger a tray notification and banner text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LowQuotaAlert {
    pub profile_id: u64,
    pub title: String,
    pub body: String,
    pub banner_msg: String,
}

/// Tracks which profiles have already fired a low-quota alert so repeated
/// refreshes do not spam the user until quota recovers above `threshold`.
#[derive(Default, Debug)]
pub struct AlertTracker {
    alerted: HashSet<u64>,
}

impl AlertTracker {
    pub fn evaluate(
        &mut self,
        profile_id: u64,
        email: &str,
        data: &Status,
        threshold: u64,
        lang: usize,
    ) -> Option<LowQuotaAlert> {
        if threshold == 0 {
            self.alerted.clear();
            return None;
        }
        let min_left = [data.short, data.week]
            .into_iter()
            .flatten()
            .map(|w| w.left)
            .min();
        match min_left {
            Some(left) if left <= threshold => {
                if self.alerted.insert(profile_id) {
                    let lang = lang.min(3);
                    let title = [
                        "Nivo · Низкий лимит",
                        "Nivo · Low quota",
                        "Nivo · Limite basso",
                        "Nivo · 额度不足",
                    ][lang]
                        .to_owned();
                    let body = format!("{email} · {left}% (≤ {threshold}%)");
                    let banner_msg = format!("{email} · ≤ {threshold}%");
                    Some(LowQuotaAlert {
                        profile_id,
                        title,
                        body,
                        banner_msg,
                    })
                } else {
                    None
                }
            }
            Some(_) => {
                // Quota recovered strictly above the threshold: re-arm future alerts.
                self.alerted.remove(&profile_id);
                None
            }
            None => {
                // Rate limit unavailable (transient warning); keep current suppression state.
                None
            }
        }
    }

    /// Reconcile suppression state when the user changes `threshold`.
    pub fn on_threshold_changed(&mut self, threshold: u64, profiles: &[Profile]) {
        if threshold == 0 {
            self.alerted.clear();
            return;
        }
        self.alerted.retain(|id| {
            profiles.iter().any(|p| {
                p.id == *id
                    && p.data.as_ref().is_some_and(|d| {
                        [d.short, d.week]
                            .into_iter()
                            .flatten()
                            .any(|w| w.left <= threshold)
                    })
            })
        });
    }

    pub fn on_profile_removed(&mut self, profile_id: u64) {
        self.alerted.remove(&profile_id);
    }

    #[cfg(test)]
    pub fn is_alerted(&self, profile_id: u64) -> bool {
        self.alerted.contains(&profile_id)
    }
}

/// Display a native Windows system tray notification (`NIF_INFO`) attached to
/// the existing `tray-icon` window handle without spawning the UI process.
pub fn show_tray_balloon(tray_hwnd: HWND, title: &str, body: &str) -> bool {
    if tray_hwnd.is_null() {
        return false;
    }
    // `tray-icon` registers its Win32 icon under `tray_hwnd` with a sequential
    // internal `uID` starting at 1. Probing `1..=8` finds the registered icon
    // cleanly without creating a second tray icon.
    for uid in 1..=8u32 {
        if windows::show_tray_balloon(tray_hwnd, uid, title, body, true, true) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Window;

    fn status_with(week: Option<u64>, short: Option<u64>) -> Status {
        Status {
            email: "user@example.test".into(),
            plan: "Plus".into(),
            week: week.map(|left| Window { left, reset: None }),
            short: short.map(|left| Window { left, reset: None }),
            ..Default::default()
        }
    }

    #[test]
    fn fires_once_suppresses_duplicates_and_rearms_after_recovery() {
        let mut tracker = AlertTracker::default();

        // Disabled threshold never alerts.
        assert!(
            tracker
                .evaluate(1, "user@example.test", &status_with(Some(5), None), 0, 1)
                .is_none()
        );

        // Above threshold does not alert.
        assert!(
            tracker
                .evaluate(
                    1,
                    "user@example.test",
                    &status_with(Some(40), Some(30)),
                    20,
                    1
                )
                .is_none()
        );

        // First crossing <= threshold fires once.
        let alert = tracker
            .evaluate(
                1,
                "user@example.test",
                &status_with(Some(40), Some(15)),
                20,
                1,
            )
            .expect("expected initial low-quota alert");
        assert_eq!(alert.profile_id, 1);
        assert_eq!(alert.banner_msg, "user@example.test · ≤ 20%");
        assert!(alert.body.contains("15%"));
        assert!(tracker.is_alerted(1));

        // Repeated refreshes while still <= threshold are suppressed.
        assert!(
            tracker
                .evaluate(
                    1,
                    "user@example.test",
                    &status_with(Some(40), Some(10)),
                    20,
                    1
                )
                .is_none()
        );
        // Transient unreadable quota does not clear suppression.
        assert!(
            tracker
                .evaluate(1, "user@example.test", &status_with(None, None), 20, 1)
                .is_none()
        );
        assert!(tracker.is_alerted(1));

        // Recovery strictly above threshold clears suppression.
        assert!(
            tracker
                .evaluate(
                    1,
                    "user@example.test",
                    &status_with(Some(60), Some(25)),
                    20,
                    1
                )
                .is_none()
        );
        assert!(!tracker.is_alerted(1));

        // Next drop below threshold alerts again.
        let second = tracker
            .evaluate(
                1,
                "user@example.test",
                &status_with(Some(20), Some(50)),
                20,
                0,
            )
            .expect("expected second alert after recovery");
        assert_eq!(second.title, "Nivo · Низкий лимит");
    }

    #[test]
    fn profiles_are_tracked_independently() {
        let mut tracker = AlertTracker::default();
        assert!(
            tracker
                .evaluate(1, "a@example.test", &status_with(Some(10), None), 15, 1)
                .is_some()
        );
        assert!(
            tracker
                .evaluate(2, "b@example.test", &status_with(Some(10), None), 15, 1)
                .is_some()
        );
        tracker.on_profile_removed(1);
        assert!(!tracker.is_alerted(1));
        assert!(tracker.is_alerted(2));
    }
}
