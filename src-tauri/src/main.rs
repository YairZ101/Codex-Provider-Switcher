#![cfg_attr(not(test), windows_subsystem = "windows")]
mod bridge;
mod engine;
#[cfg(windows)]
mod foreground;
mod geometry;
#[cfg(test)]
mod live_qa;
mod metadata;
mod protocol;
mod rpc;
mod target;
mod visibility;

use geometry::Rect;
use std::{error::Error, fs, path::PathBuf};
use std::{sync::Mutex, thread, time::Duration};
use tauri::{
    menu::{MenuBuilder, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow,
    WindowEvent,
};
use visibility::{Change, Target, Visibility};

type ResultBox<T> = Result<T, Box<dyn Error>>;

// Opt-in local diagnostics. Never record engine requests, responses or progress.
fn diagnostic(app: &AppHandle, message: &str) {
    use std::io::Write;
    if !std::env::args_os().any(|arg| arg == "--diagnostics") {
        return;
    }
    if let Ok(dir) = app.path().app_config_dir() {
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut log) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("dock-startup.log"))
        {
            let _ = writeln!(log, "{}", message.chars().take(350).collect::<String>());
        }
    }
}

#[tauri::command]
fn preview_status(window: WebviewWindow, message: String) {
    diagnostic(
        window.app_handle(),
        &format!("{}: {message}", window.label()),
    );
}

fn work_area(m: &Monitor) -> Rect {
    let area = m.work_area();
    Rect {
        x: area.position.x,
        y: area.position.y,
        w: area.size.width as i32,
        h: area.size.height as i32,
    }
}

fn bounds(window: &WebviewWindow) -> tauri::Result<Rect> {
    let p = window.outer_position()?;
    let s = window.outer_size()?;
    Ok(Rect {
        x: p.x,
        y: p.y,
        w: s.width as i32,
        h: s.height as i32,
    })
}

fn place(window: &WebviewWindow, rect: Rect) -> tauri::Result<()> {
    let current = bounds(window)?;
    if (rect.x, rect.y) != (current.x, current.y) {
        window.set_position(PhysicalPosition::new(rect.x, rect.y))?;
    }
    if (rect.w, rect.h) != (current.w, current.h) {
        window.set_size(PhysicalSize::new(rect.w as u32, rect.h as u32))?;
    }
    Ok(())
}

fn file(app: &AppHandle) -> tauri::Result<PathBuf> {
    Ok(app.path().app_config_dir()?.join("dock-position.json"))
}

fn save_position(app: &AppHandle, rail: Rect) -> ResultBox<()> {
    let path = file(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec(&(rail.x, rail.y))?)?;
    Ok(())
}

fn layout(window: &WebviewWindow, mode: &str, panel: &str, snap: bool) -> ResultBox<bool> {
    if window.label() != "rail" {
        return Err("Only the dock may control placement".into());
    }
    let app = window.app_handle();
    let mut rail = bounds(window)?;
    if mode == "init" || mode == "reset" {
        let saved = if mode == "reset" {
            None
        } else {
            file(app)
                .ok()
                .and_then(|path| fs::read(path).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
        };
        let mut areas = Vec::new();
        if let Some(primary) = window.primary_monitor()? {
            areas.push(work_area(&primary));
        }
        areas.extend(window.available_monitors()?.iter().map(work_area));
        rail = geometry::restored(&areas, saved, rail.w, rail.h, window.scale_factor()?);
        place(window, rail)?;
    }
    let monitor = window
        .current_monitor()?
        .or(window.primary_monitor()?)
        .ok_or("No display found")?;
    let scale = monitor.scale_factor();
    let area = work_area(&monitor);
    let px = |logical: f64| (logical * scale).round() as i32;
    rail.w = px(110.);
    rail.h = px(255.);
    if mode == "flip" {
        let left = rail.x - area.x < (area.w - rail.w) / 2;
        rail.x = if left {
            area.x + area.w - rail.w
        } else {
            area.x
        };
    }
    if mode != "track" && mode != "present" {
        rail = geometry::dock(area, rail, scale, snap && mode == "settle");
        place(window, rail)?;
        if matches!(mode, "init" | "settle" | "flip" | "reset") {
            if let Err(e) = save_position(app, rail) {
                eprintln!("Could not save dock placement: {e}");
            }
        }
    }
    let status = matches!(panel, "progress" | "complete");
    let (width, height) = if status {
        (302., 126.)
    } else if panel == "notice" {
        (338., 260.)
    } else {
        (338., 408.)
    };
    let (panel_rect, right) = geometry::flyout(area, rail, px(width), px(height), scale);
    // The rail can finish loading before Tauri registers the second WebView.
    // A closed panel needs no detail window, even during startup.
    let Some(flyout) = app.get_webview_window("flyout") else {
        if panel == "closed" {
            return Ok(right);
        }
        return Err("Missing detail window".into());
    };
    if panel == "closed" || !window.is_visible()? || !gate(app, |v, target| v.permits(target)) {
        if flyout.is_visible()? {
            display(&flyout, false, false)?;
        }
    } else {
        place(&flyout, panel_rect)?;
        if !flyout.is_visible()? && gate(app, |v, target| v.permits(target)) {
            // Only a direct click in this dock can activate the picker.
            let activate = !status && mode == "present" && gate(app, |_, t| t == Target::Dock);
            display(&flyout, true, activate)?;
        }
    }
    Ok(right)
}

#[tauri::command]
fn arrange(window: WebviewWindow, mode: String, panel: String, snap: bool) -> Result<bool, String> {
    let result = layout(&window, &mode, &panel, snap).map_err(|e| e.to_string());
    if mode != "track" {
        diagnostic(window.app_handle(), &format!("{mode} {panel}: {result:?}"));
    }
    result
}

#[tauri::command]
fn drag_rail(window: WebviewWindow, offset_x: f64, offset_y: f64) -> Result<(), String> {
    if window.label() != "rail" {
        return Err("Only the dock can be dragged".into());
    }
    // Windows reports physical cursor coordinates across the virtual desktop.
    // Recompute the grip offset at the current display scale as monitors change.
    let cursor = window.cursor_position().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let x = (cursor.x - offset_x.clamp(0., 110.) * scale).round() as i32;
    let y = (cursor.y - offset_y.clamp(0., 255.) * scale).round() as i32;
    window
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|e| e.to_string())
}

fn control(app: &AppHandle, message: &str) {
    let _ = app.emit_to("rail", "dock-control", message);
}

#[derive(Default)]
struct MonitorState {
    visibility: Visibility,
    #[cfg(windows)]
    foreground: foreground::Foreground,
}

fn gate<R>(app: &AppHandle, f: impl FnOnce(&mut Visibility, Target) -> R) -> R {
    let state = app.state::<Mutex<MonitorState>>();
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(windows)]
    let target = state.foreground.read();
    #[cfg(not(windows))]
    let target = Target::Codex;
    f(&mut state.visibility, target)
}

fn display(window: &WebviewWindow, show: bool, activate: bool) -> tauri::Result<()> {
    #[cfg(windows)]
    return foreground::display(window, show, activate);
    #[cfg(not(windows))]
    if show {
        window.show()?;
        if activate {
            window.set_focus()?;
        }
        Ok(())
    } else {
        window.hide()
    }
}

// All top-level visibility changes happen on the event loop. Never hold the
// monitor lock while calling Tauri: window events can re-enter this code.
fn reconcile(app: &AppHandle) {
    let Some(rail) = app.get_webview_window("rail") else {
        return;
    };
    match gate(app, |v, target| v.update(target)) {
        Change::Show => {
            if display(&rail, true, false).is_err() {
                gate(app, |v, _| v.retry());
                return;
            }
            diagnostic(app, "Showing dock for Codex");
            // Ask the controller to restore its current panel without taking focus.
            control(app, "show");
        }
        Change::Hide => {
            let mut failed = false;
            for label in ["flyout", "rail"] {
                if let Some(window) = app.get_webview_window(label) {
                    failed |= display(&window, false, false).is_err();
                }
            }
            if failed {
                gate(app, |v, _| v.retry());
            }
            diagnostic(app, "Hiding dock");
        }
        Change::None => {}
    }
}

fn monitor_focus(app: AppHandle) {
    reconcile(&app);
    thread::spawn(move || loop {
        thread::sleep(Duration::from_millis(90));
        if gate(&app, |v, t| v.needs_update(t)) {
            let handle = app.clone();
            if app.run_on_main_thread(move || reconcile(&handle)).is_err() {
                break;
            }
        }
    });
}

fn set_paused(app: &AppHandle, paused: bool) {
    gate(app, |v, _| v.pause(paused));
    reconcile(app);
    if paused {
        control(app, "close");
    }
}

fn toggle(app: &AppHandle) {
    let paused = gate(app, |v, _| v.paused());
    set_paused(app, !paused);
}

fn main() {
    tauri::Builder::default()
        .manage(Mutex::new(MonitorState::default()))
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            set_paused(app, false)
        }))
        .invoke_handler(tauri::generate_handler![
            arrange,
            drag_rail,
            preview_status,
            bridge::engine
        ])
        .setup(|app| {
            // Position both hidden WebViews before checking the foreground app.
            let rail = app
                .get_webview_window("rail")
                .ok_or("Missing dock window")?;
            if let Err(error) = layout(&rail, "init", "closed", false) {
                diagnostic(app.handle(), &error.to_string());
                eprintln!("Initial placement failed: {error}");
                rail.center()?;
            }
            monitor_focus(app.handle().clone());
            diagnostic(
                app.handle(),
                &format!(
                    "Dock visible {:?}, bounds {:?}",
                    rail.is_visible(),
                    bounds(&rail)
                ),
            );
            let quit = MenuItem::with_id(app, "quit", "Exit", true, None::<&str>)?;
            let menu = MenuBuilder::new(app)
                .text("toggle", "Pause or resume dock in Codex")
                .text("settings", "Settings…")
                .text("reset", "Reset dock position")
                .separator()
                .item(&quit)
                .build()?;
            app.manage(bridge::ExitItem(quit));
            TrayIconBuilder::new()
                .tooltip("Codex Provider Switcher")
                .icon(
                    app.default_window_icon()
                        .ok_or("Missing tray icon")?
                        .clone(),
                )
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "toggle" => toggle(app),
                    "settings" | "reset" => {
                        set_paused(app, false);
                        control(app, event.id().as_ref());
                    }
                    "quit" => bridge::exit_if_idle(app),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. }
                if window.label() == "rail" =>
            {
                control(window.app_handle(), "moved");
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                if window.label() == "rail" {
                    set_paused(window.app_handle(), true);
                } else {
                    control(window.app_handle(), "close");
                }
            }
            _ => {}
        })
        .run(tauri::generate_context!())
        .expect("Could not start Codex Provider Switcher");
}
