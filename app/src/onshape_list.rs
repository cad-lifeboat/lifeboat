//! The list behind "Choose documents": it reads the account's documents and exports nothing.
use super::*;
use onshape_export::{DocumentChoices, Event, Options};

/// Reads the list in the same browser an export uses. While it reads, no export can start, and
/// `onshape_stop` ends it. Steps and the request to sign in arrive as "onshape-list".
#[tauri::command]
pub async fn onshape_list_documents(
    app: AppHandle,
    output_dir: String,
    slow: Option<bool>,
    company_documents: Option<bool>,
    address: Option<String>,
) -> Result<DocumentChoices, String> {
    let out = onshape_export::output_folder(&PathBuf::from(output_dir))?;
    let mut options = Options::new(profile_dir(&app)?, out.clone());
    options.window_geometry = window_geometry(&app);
    options.browser_cleanup = Some(app.state::<OnshapeState>().browser.clone());
    options.keep_browser_open = true;
    options.saved_sign_in = signs_in_by_itself(&options.profile_dir);
    // The list an export with these choices reads.
    options.company_documents = company_documents.unwrap_or(false);
    options.host = match address {
        Some(text) => onshape_address(&text)?,
        None => None,
    };
    options.hold_file = options
        .profile_dir
        .parent()
        .map(|dir| dir.join("onshape-hold.json"));
    // Only read, to say which documents have saved files.
    options.state_file = Some(out.join(STATE_FILE));
    options.min_interval = min_interval(slow.unwrap_or(false));
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let state = app.state::<OnshapeState>();
        let mut running = state.running.lock().unwrap();
        if running.is_some() || state.quitting.load(Ordering::SeqCst) {
            return Err("An export is already running. Wait for it to finish, or stop it.".into());
        }
        *running = Some(Running {
            cancel: cancel.clone(),
            pace: None,
            pause: Arc::new(AtomicBool::new(false)),
            folder: None,
        });
    }
    let window = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let forward = |event: Event| {
            let _ = window.emit("onshape-list", event);
        };
        onshape_export::list_documents(&options, &forward, cancel)
    })
    .await;
    *app.state::<OnshapeState>().running.lock().unwrap() = None;
    result.map_err(|e| e.to_string())?
}
