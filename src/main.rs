#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod backup;
mod chat;
mod diagnostics;
mod notes;
mod project;
mod storage;
mod terminal;
mod theme;
mod todo;
mod updater;
mod workspace;
use app::TodoApp;
use eframe::egui;
use storage::{data_path, lock_instance};
fn show_startup_error(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
        let title: Vec<u16> = "Rust Todo".encode_utf16().chain(Some(0)).collect();
        let body: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                body.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}
fn window_options() -> eframe::NativeOptions {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/todo.png"))
        .expect("embedded Todo icon");
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1500., 860.])
            .with_min_inner_size([1127., 650.])
            .with_maximized(true)
            .with_icon(icon),
        persist_window: false,
        ..Default::default()
    }
}
fn main() -> eframe::Result<()> {
    if chat::handle_command_line() || updater::handle_command_line() {
        return Ok(());
    }
    let _instance_lock = match lock_instance(&data_path()) {
        Ok(lock) => lock,
        Err(error) => {
            show_startup_error(&error);
            return Ok(());
        }
    };
    let data_dir = data_path()
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .to_path_buf();
    if let Err(error) = backup::recover(&data_dir) {
        show_startup_error(&format!(
            "恢复未完成，为保护数据暂不启动应用。请检查存储空间后重试。\n{error}"
        ));
        return Ok(());
    }
    diagnostics::install_panic_hook(data_dir.clone());
    let result = eframe::run_native(
        "Rust Todo",
        window_options(),
        Box::new(|cc| Ok(Box::new(TodoApp::new(cc)))),
    );
    if let Err(error) = &result {
        diagnostics::record_error(&data_dir, "程序运行", &error.to_string(), &[]);
    }
    result
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn starts_maximized() {
        let opts = super::window_options();
        assert_eq!(opts.viewport.maximized, Some(true));
        assert!(!opts.persist_window);
    }
    #[test]
    fn embedded_icon_decodes() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/todo.png")).unwrap();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        assert_eq!(icon.rgba[3], 0);
    }
}
