//! Opens a folder or a library project in a new Oleafly window.
//!
//! The new window is a second Oleafly process on the same data folder, started
//! with `--new-window`. That process leaves the work only one Oleafly may do at
//! a time to the first one: the single-instance lock, links, quick capture,
//! background research tasks, the MCP server and the cleanups at startup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

use oleafly_cli::app_paths::Platform;
use oleafly_cli::daemon::client::{self, SpawnSpec, APPIMAGE_ENV};
use tauri::{AppHandle, Runtime};

use crate::open_request::OPEN_FOLDER_FLAG;

pub(crate) const NEW_WINDOW_FLAG: &str = "--new-window";
/// `--open-project=<id>` names the library project an extra window opens. It is
/// one argument so the folder parser in `open_request` skips it as an option.
pub(crate) const OPEN_PROJECT_FLAG: &str = "--open-project";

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

/// What a new window opens.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Opens<'a> {
    Folder(&'a Path),
    Project(&'a str),
}

fn valid_project_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn project_in(args: impl IntoIterator<Item = OsString>) -> Option<String> {
    let mut args = args.into_iter().skip(1);
    if !args.by_ref().any(|argument| argument == NEW_WINDOW_FLAG) {
        return None;
    }
    args.take_while(|argument| argument != "--")
        .find_map(|argument| {
            let text = argument.to_str()?;
            let id = text.strip_prefix(OPEN_PROJECT_FLAG)?.strip_prefix('=')?;
            valid_project_id(id).then(|| id.to_string())
        })
}

/// The library project this extra window was started for, handed out once.
pub(crate) fn take_launch_project_id() -> Option<String> {
    static PROJECT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    PROJECT
        .get_or_init(|| Mutex::new(project_in(std::env::args_os())))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

fn spawn_spec(
    platform: Platform,
    exe: &Path,
    appimage: Option<&Path>,
    cwd: &Path,
    opens: Opens<'_>,
) -> SpawnSpec {
    let (program, env_remove) = match appimage {
        Some(image) if platform == Platform::Linux => (image.to_path_buf(), APPIMAGE_ENV.to_vec()),
        _ => (exe.to_path_buf(), Vec::new()),
    };
    SpawnSpec {
        program,
        args: match opens {
            Opens::Folder(folder) => vec![
                OsString::from(NEW_WINDOW_FLAG),
                OsString::from(OPEN_FOLDER_FLAG),
                folder.as_os_str().to_os_string(),
            ],
            Opens::Project(id) => vec![
                OsString::from(NEW_WINDOW_FLAG),
                OsString::from(format!("{OPEN_PROJECT_FLAG}={id}")),
            ],
        },
        cwd: cwd.to_path_buf(),
        env_remove,
        windows_flags: 0,
    }
}

/// Starts a new Oleafly window that opens a folder or a library project.
pub(crate) fn launch(opens: Opens<'_>) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("The new window could not start: {error}"))?;
    let cwd = crate::paths::oleafly_root().unwrap_or_else(|_| std::env::temp_dir());
    let spec = spawn_spec(
        Platform::current(),
        &exe,
        crate::daemon_handoff::appimage().as_deref(),
        &cwd,
        opens,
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
    launch(Opens::Folder(&folder))?;
    Ok(true)
}

#[tauri::command]
pub async fn open_folder_in_new_window(app: AppHandle) -> Result<bool, String> {
    pick_and_launch(app).await
}

#[tauri::command]
pub fn open_project_in_new_window(project_id: String) -> Result<(), String> {
    if !valid_project_id(&project_id) {
        return Err(format!("Not a project ID: {project_id}"));
    }
    launch(Opens::Project(&project_id))
}

/// The page asks once, at startup, which library project to open.
#[tauri::command]
pub fn take_launch_project() -> Option<String> {
    take_launch_project_id()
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
            Opens::Folder(Path::new("/srv/Thèse #1")),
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
            Opens::Folder(Path::new("/home/me/paper")),
        );
        assert_eq!(spec.program, PathBuf::from("/home/me/Oleafly.AppImage"));
        assert_eq!(spec.env_remove, APPIMAGE_ENV.to_vec());
    }

    #[test]
    fn a_library_project_goes_in_one_argument_the_folder_parser_skips() {
        let spec = spawn_spec(
            Platform::Linux,
            Path::new("/usr/bin/oleafly"),
            None,
            Path::new("/data"),
            Opens::Project("linked-74760108fd9b"),
        );
        assert_eq!(
            spec.args,
            argv(&["--new-window", "--open-project=linked-74760108fd9b"])
        );
        let launched: Vec<OsString> = std::iter::once(OsString::from("oleafly"))
            .chain(spec.args.iter().cloned())
            .collect();
        assert!(crate::open_request::parse_argv(
            &launched,
            Some(Path::new("/data")),
            crate::open_request::ParseRules::native()
        )
        .is_empty());
        assert_eq!(
            project_in(launched),
            Some("linked-74760108fd9b".to_string())
        );
    }

    #[test]
    fn only_an_extra_window_with_a_plain_id_opens_a_project() {
        assert_eq!(project_in(argv(&["oleafly", "--open-project=abc"])), None);
        assert_eq!(
            project_in(argv(&["oleafly", "--new-window", "--open-project=../etc"])),
            None
        );
        assert_eq!(
            project_in(argv(&[
                "oleafly",
                "--new-window",
                "--",
                "--open-project=abc"
            ])),
            None
        );
        assert_eq!(
            project_in(argv(&["oleafly", "--new-window", "--open-project=p_1.2-x"])),
            Some("p_1.2-x".to_string())
        );
    }
}
