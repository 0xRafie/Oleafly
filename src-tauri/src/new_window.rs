//! Opens a folder in a new Oleafly window.
//!
//! The new window is a second Oleafly process on the same data folder, started
//! with `--new-window`. That process leaves the work only one Oleafly may do at
//! a time to the first one: the single-instance lock, links, quick capture,
//! background research tasks, the MCP server and the cleanups at startup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use oleafly_cli::app_paths::Platform;
use oleafly_cli::daemon::client::{self, SpawnSpec, APPIMAGE_ENV};
use tauri::{AppHandle, Runtime};

use crate::open_request::OPEN_FOLDER_FLAG;

pub(crate) const NEW_WINDOW_FLAG: &str = "--new-window";

/// The refusal an extra window gives for work that belongs to the first one.
pub(crate) const FIRST_WINDOW_ONLY: &str =
    "Only the first Oleafly window can do this. Switch to that window and try again.";

/// Lets the page know it runs in an extra window, so it leaves update checks
/// to the first one.
pub(crate) const INIT_SCRIPT: &str = "window.__OLEAFLY_EXTRA_WINDOW__ = true;";

pub(crate) fn refuse_in_extra_window() -> Result<(), String> {
    if this_launch() {
        Err(FIRST_WINDOW_ONLY.to_string())
    } else {
        Ok(())
    }
}

pub(crate) fn requested(args: impl IntoIterator<Item = OsString>) -> bool {
    args.into_iter()
        .skip(1)
        .take_while(|argument| argument != "--")
        .any(|argument| argument == NEW_WINDOW_FLAG)
}

/// True when this process was started as an extra window by another Oleafly.
pub(crate) fn this_launch() -> bool {
    static EXTRA: OnceLock<bool> = OnceLock::new();
    *EXTRA.get_or_init(|| requested(std::env::args_os()))
}

fn spawn_spec(
    platform: Platform,
    exe: &Path,
    appimage: Option<&Path>,
    cwd: &Path,
    folder: &Path,
) -> SpawnSpec {
    let (program, env_remove) = match appimage {
        Some(image) if platform == Platform::Linux => (image.to_path_buf(), APPIMAGE_ENV.to_vec()),
        _ => (exe.to_path_buf(), Vec::new()),
    };
    SpawnSpec {
        program,
        args: vec![
            OsString::from(NEW_WINDOW_FLAG),
            OsString::from(OPEN_FOLDER_FLAG),
            folder.as_os_str().to_os_string(),
        ],
        cwd: cwd.to_path_buf(),
        env_remove,
        windows_flags: 0,
    }
}

/// Starts a new Oleafly window that opens `folder`.
pub(crate) fn launch(folder: &Path) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("The new window could not start: {error}"))?;
    let cwd = crate::paths::oleafly_root().unwrap_or_else(|_| std::env::temp_dir());
    let spec = spawn_spec(
        Platform::current(),
        &exe,
        crate::daemon_handoff::appimage().as_deref(),
        &cwd,
        folder,
    );
    client::spawn(&spec)
        .map(|_| ())
        .map_err(|error| format!("The new window could not start: {error}"))
}

async fn pick_folder<R: Runtime>(app: &AppHandle<R>) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::DialogExt;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title(crate::i18n::t("dialog.openFolder.title"))
        .pick_folder(move |selection| {
            let _ = sender.send(selection);
        });
    let Some(selection) = receiver
        .await
        .map_err(|_| crate::project_rebind::folder_picker_failed())?
    else {
        return Ok(None);
    };
    selection
        .into_path()
        .map(Some)
        .map_err(|_| crate::project_rebind::folder_picker_failed())
}

/// Asks for a folder and opens it in a new window. False when the picker was
/// cancelled.
pub(crate) async fn pick_and_launch<R: Runtime>(app: AppHandle<R>) -> Result<bool, String> {
    let Some(folder) = pick_folder(&app).await? else {
        return Ok(false);
    };
    launch(&folder)?;
    Ok(true)
}

#[tauri::command]
pub async fn open_folder_in_new_window(app: AppHandle) -> Result<bool, String> {
    pick_and_launch(app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_flag_marks_an_extra_window() {
        assert!(requested(argv(&[
            "oleafly",
            "--new-window",
            "--open-folder",
            "/srv/paper"
        ])));
        assert!(!requested(argv(&[
            "oleafly",
            "--open-folder",
            "/srv/paper"
        ])));
        assert!(!requested(argv(&["oleafly"])));
    }

    #[test]
    fn the_program_name_and_folders_after_a_double_dash_are_not_the_flag() {
        assert!(!requested(argv(&["--new-window"])));
        assert!(!requested(argv(&["oleafly", "--", "--new-window"])));
    }

    #[test]
    fn the_new_window_opens_the_folder_with_the_same_program() {
        let spec = spawn_spec(
            Platform::MacOs,
            Path::new("/Applications/Oleafly.app/Contents/MacOS/oleafly"),
            None,
            Path::new("/data"),
            Path::new("/srv/Thèse #1"),
        );
        assert_eq!(
            spec.program,
            PathBuf::from("/Applications/Oleafly.app/Contents/MacOS/oleafly")
        );
        assert_eq!(
            spec.args,
            argv(&["--new-window", "--open-folder", "/srv/Thèse #1"])
        );
        assert!(spec.env_remove.is_empty());
    }

    #[test]
    fn an_appimage_starts_the_image_again_with_a_clean_environment() {
        let spec = spawn_spec(
            Platform::Linux,
            Path::new("/tmp/.mount_oleafly/usr/bin/oleafly"),
            Some(Path::new("/home/me/Oleafly.AppImage")),
            Path::new("/data"),
            Path::new("/home/me/paper"),
        );
        assert_eq!(spec.program, PathBuf::from("/home/me/Oleafly.AppImage"));
        assert_eq!(spec.env_remove, APPIMAGE_ENV.to_vec());
    }
}
