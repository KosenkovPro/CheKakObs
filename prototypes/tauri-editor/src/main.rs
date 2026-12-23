#![windows_subsystem = "windows"]
use std::sync::{Arc, Mutex};
use vault::{Note, Result, Vault};
type State<'a> = tauri::State<'a, Mutex<Arc<Vault>>>;
#[tauri::command]
fn folder(state: State) -> Result<bool> {
    if let Some(path) = rfd::FileDialog::new().pick_folder() {
        *state.lock().unwrap() = Vault::open(&path)?.into();
        Ok(true)
    } else {
        Ok(false)
    }
}
#[tauri::command]
fn record(samples: Vec<u128>) {
    vault::record("tauri", &samples)
}
#[tauri::command]
fn ready() -> bool {
    vault::ready()
}
#[tauri::command]
async fn list(state: State<'_>, q: String, offset: usize) -> Result<Vec<String>> {
    let v = state.lock().unwrap().clone();
    tauri::async_runtime::spawn_blocking(move || v.search(&q, offset))
        .await
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn read(state: State, path: String, link: Option<String>) -> Result<Note> {
    let v = state.lock().unwrap();
    let p = match link {
        Some(l) => v.resolve(&path, &l).ok_or("Ссылка не найдена")?,
        None => path,
    };
    v.read(&p)
}
#[tauri::command]
fn changed(state: State, path: String, rev: String) -> bool {
    state.lock().unwrap().changed(&path, &rev)
}
#[tauri::command]
fn save(state: State, path: String, rev: String, text: String) -> Result<(String, Vec<String>)> {
    let revision = state.lock().unwrap().save(&path, &rev, &text)?;
    Ok((revision, vault::links(&text)))
}
fn main() {
    let v = std::env::args_os()
        .nth(1)
        .map(|p| Vault::open(p.as_ref()).unwrap())
        .unwrap_or_default();
    use tauri::Manager;
    let mut context = tauri::generate_context!();
    let secondary = std::env::var_os("CK_SECOND").is_some();
    if secondary {
        context.config_mut().app.windows[0].visible = false;
    }
    tauri::Builder::default()
        .setup(move |app| {
            if secondary {
                let w = app.get_webview_window("main").unwrap();
                let primary = w.primary_monitor()?;
                let m = w
                    .available_monitors()?
                    .into_iter()
                    .find(|m| Some(m.position()) != primary.as_ref().map(|p| p.position()))
                    .ok_or("Second monitor missing")?;
                let pos = m.position();
                let size = m.size();
                let outer = w.outer_size()?;
                w.set_position(tauri::PhysicalPosition::new(
                    pos.x + (size.width as i32 - outer.width as i32) / 2,
                    pos.y + (size.height as i32 - outer.height as i32) / 2,
                ))?;
                w.show()?;
            }
            Ok(())
        })
        .manage(Mutex::new(Arc::new(v)))
        .invoke_handler(tauri::generate_handler![
            ready, record, folder, list, read, changed, save
        ])
        .run(context)
        .unwrap()
}
