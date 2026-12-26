//! Package-specific login launch. OS startup state is authoritative; no config copy.
#[cfg(not(feature = "snap-autostart"))]
use tauri::AppHandle;
#[cfg(not(feature = "snap-autostart"))]
use tauri_plugin_autostart::ManagerExt;

#[cfg(not(feature = "snap-autostart"))]
#[tauri::command]
pub(crate) fn autostart_is_enabled(app: AppHandle) -> Result<bool, String> {
    app.autolaunch()
        .is_enabled()
        .map_err(|_| "System autostart state unavailable.".into())
}

#[cfg(not(feature = "snap-autostart"))]
#[tauri::command]
pub(crate) fn autostart_set_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let manager = app.autolaunch();
    let previous = manager
        .is_enabled()
        .map_err(|_| "System autostart state unavailable.".to_owned())?;
    if previous == enabled {
        return Ok(enabled);
    }
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    result.map_err(|_| "System autostart registration failed.".to_owned())?;
    match manager.is_enabled() {
        Ok(value) if value == enabled => Ok(value),
        _ => {
            // Roll back if the OS registration cannot be confirmed.
            if previous {
                let _ = manager.enable();
            } else {
                let _ = manager.disable();
            }
            Err("Cannot verify system autostart registration.".into())
        }
    }
}

#[cfg(feature = "snap-autostart")]
#[tauri::command]
pub(crate) fn autostart_is_enabled() -> Result<bool, String> {
    crate::snap_autostart::Registration::from_environment(|name| std::env::var_os(name))
        .and_then(|registration| registration.is_enabled())
        .map_err(|_| "System autostart state unavailable.".into())
}

#[cfg(feature = "snap-autostart")]
#[tauri::command]
pub(crate) fn autostart_set_enabled(enabled: bool) -> Result<bool, String> {
    let registration =
        crate::snap_autostart::Registration::from_environment(|name| std::env::var_os(name))
            .map_err(|_| "System autostart state unavailable.".to_owned())?;
    registration
        .set_enabled(enabled)
        .map_err(|_| "System autostart registration failed.".into())
}
