//! Native Win32 system tray controller owned exclusively by NIVO Core.
//!
//! Uses `tray-icon` driven directly by Core's native Win32 `GetMessageW` loop
//! (zero `eframe`/`egui`/OpenGL). Rasterizes the quota badge only when the
//! displayed percentage or low-quota warning color actually changes.

use crate::{
    core::notifications::{LowQuotaAlert, show_tray_balloon},
    meter,
    store::State,
};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent, menu::MenuEvent,
};

/// High-level tray interaction translated for Core's runtime loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    Settings,
    Select(u64),
    Quit,
}

impl TrayAction {
    pub fn from_menu_id(id: &str) -> Self {
        if id == "quit" {
            Self::Quit
        } else if id == "settings" {
            Self::Settings
        } else if let Some(key) = id
            .strip_prefix("select-")
            .and_then(|value| value.parse::<u64>().ok())
        {
            Self::Select(key)
        } else {
            Self::Open
        }
    }
}

pub struct TrayController {
    icon: TrayIcon,
    value: Option<(u64, bool)>,
    label: String,
    items: meter::Items,
}

impl TrayController {
    /// Creates the system tray icon and wires `tray-icon` / `muda` callbacks
    /// to forward only actionable clicks and menu commands to `on_action`.
    pub fn new(
        state: &State,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let on_action = std::sync::Arc::new(on_action);
        {
            let notify = on_action.clone();
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                notify(TrayAction::from_menu_id(event.id.as_ref()));
            }));
        }
        {
            let notify = on_action;
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                ) {
                    notify(TrayAction::Open);
                }
            }));
        }

        let items = meter::Items::from_state(state);
        let menu = items.menu();
        let initial_icon = tray_icon::Icon::from_rgba(crate::logo(), 64, 64)
            .map_err(|e| format!("Tray icon init failed: {e}"))?;
        let icon = TrayIconBuilder::new()
            .with_id("nivo")
            .with_tooltip("Nivo")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_icon(initial_icon)
            .build()
            .map_err(|e| format!("Tray icon creation failed: {e}"))?;

        let mut controller = Self {
            icon,
            value: None,
            label: "Nivo".into(),
            items,
        };
        controller.sync(state);
        Ok(controller)
    }

    /// Synchronize tray menu, icon badge/warning color, and tooltip with `state`.
    pub fn sync(&mut self, state: &State) {
        let items = meter::Items::from_state(state);
        if items != self.items {
            self.icon.set_menu(Some(Box::new(items.menu())));
            self.items = items;
        }

        let value = meter::value(state).map(|n| (n, state.threshold > 0 && n <= state.threshold));
        if self.value != value {
            let (pixels, size) = match value {
                Some((percent, low)) => (meter::pixels(percent, low), 32),
                None => (crate::logo(), 64),
            };
            if let Ok(icon) = tray_icon::Icon::from_rgba(pixels, size, size)
                && self.icon.set_icon(Some(icon)).is_ok()
            {
                self.value = value;
            }
        }

        let label = meter::tooltip(state);
        if self.label != label && self.icon.set_tooltip(Some(&label)).is_ok() {
            self.label = label;
        }
    }

    /// Emit a native Windows system tray notification without launching UI.
    pub fn show_alert(&self, alert: &LowQuotaAlert) -> bool {
        show_tray_balloon(self.icon.window_handle(), &alert.title, &alert.body)
    }
}

impl Drop for TrayController {
    fn drop(&mut self) {
        MenuEvent::set_event_handler::<fn(MenuEvent)>(None);
        TrayIconEvent::set_event_handler::<fn(TrayIconEvent)>(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tray_menu_ids() {
        assert_eq!(TrayAction::from_menu_id("open"), TrayAction::Open);
        assert_eq!(TrayAction::from_menu_id("settings"), TrayAction::Settings);
        assert_eq!(TrayAction::from_menu_id("quit"), TrayAction::Quit);
        assert_eq!(
            TrayAction::from_menu_id("select-42"),
            TrayAction::Select(42)
        );
        assert_eq!(TrayAction::from_menu_id("select-bad"), TrayAction::Open);
    }
}
