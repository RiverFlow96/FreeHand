#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let server = tauri::async_runtime::block_on(freehand_native::start_fixture())?;
            let address: tauri::Url = server.address.parse()?;
            let origin = address.origin();
            app.manage(server);
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(address))
                .title("Freehand — offline Rust preview")
                .inner_size(1280.0, 800.0)
                .min_inner_size(800.0, 600.0)
                .on_navigation(move |url| {
                    // Only the service's origin may navigate; no remote page can access IPC.
                    url.origin() == origin
                })
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Freehand Rust fixture failed");
}
