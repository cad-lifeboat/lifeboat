//! The folder an export saves into: whether it is there, and what to say when it is not.

use std::path::Path;

/// A network folder can stop answering, and a call into it then never comes back.
pub const NO_ANSWER: &str = "The folder does not answer. Check the disk, or the connection to the network folder, then try again.";

/// A remembered output must still exist: recreating it could write onto a mount point
/// after its removable drive was disconnected. Folder creation belongs in the picker, except for
/// the folder the app itself suggests ([`make_suggested`]).
pub fn require_output_folder(path: &Path) -> Result<(), String> {
    match problem(path) {
        None => Ok(()),
        Some(problem) => Err(format!("{problem} {}", advice(path))),
    }
}

/// The same for the folder of a backup. An export saved into it before, so an empty one is only the
/// place where the disk belongs.
pub fn require_backup_folder(path: &Path) -> Result<(), String> {
    require_output_folder(path)?;
    match std::fs::read_dir(path).map(|mut entries| entries.next().is_some()) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "The folder \"{}\" is empty. Connect your backup disk again. If you emptied the folder yourself, start a new export of everything into it.",
            shown(path)
        )),
        Err(error) => Err(format!(
            "The folder \"{}\" could not be read ({error}). Check the disk, then try again.",
            shown(path)
        )),
    }
}

/// Make the folder the app suggested, which nobody has made yet. Any other folder stays as it is.
pub fn make_suggested(path: &Path, suggested: &Path) -> Result<(), String> {
    if path != suggested || path.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(path).map_err(|error| {
        format!(
            "The folder \"{}\" could not be made ({error}). Choose another folder.",
            shown(path)
        )
    })
}

/// What is wrong with the folder, as one sentence that names it.
pub fn problem(path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        Some("No folder is chosen yet.".into())
    } else if path.is_dir() {
        None
    } else if path.exists() {
        Some(format!("\"{}\" is not a folder.", shown(path)))
    } else {
        Some(format!("The folder \"{}\" is not there.", shown(path)))
    }
}

fn advice(path: &Path) -> &'static str {
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    if !path.exists() && on_another_drive(&shown(path), &system) {
        "Reconnect its drive, or choose another folder."
    } else {
        "Choose another folder."
    }
}

/// The path as the person knows it, without the prefix Windows uses for long paths.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{share}");
    }
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// Where external disks and network folders are found on macOS, Linux, and Windows.
fn on_another_drive(path: &str, system: &str) -> bool {
    let letter = path.as_bytes();
    let windows = letter.len() > 1 && letter[0].is_ascii_alphabetic() && letter[1] == b':';
    ["/Volumes/", "/media/", "/run/media/", "/mnt/", r"\\"]
        .iter()
        .any(|start| path.starts_with(start))
        || (windows && !path[..2].eq_ignore_ascii_case(system))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_outputs_are_never_created() {
        let root = tempfile::tempdir().unwrap();
        assert!(require_output_folder(root.path()).is_ok());
        let missing = root.path().join("unplugged").join("export");
        let error = require_output_folder(&missing).unwrap_err();
        assert!(error.contains(&missing.display().to_string()), "{error}");
        // The folder for temporary files can be on a drive of its own.
        assert!(error.contains("is not there. "), "{error}");
        assert!(error.ends_with("hoose another folder."), "{error}");
        assert!(!missing.parent().unwrap().exists());
        assert!(require_output_folder(Path::new("relative")).is_err());
        assert!(require_output_folder(Path::new("")).is_err());
        let file = root.path().join("file");
        std::fs::write(&file, b"").unwrap();
        let error = require_output_folder(&file).unwrap_err();
        assert!(error.contains("is not a folder. Choose another"), "{error}");
    }

    #[test]
    fn an_empty_folder_is_not_the_folder_of_a_backup() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("backup");
        let error = require_backup_folder(&folder).unwrap_err();
        assert!(error.contains("is not there. "), "{error}");
        std::fs::create_dir(&folder).unwrap();
        let error = require_backup_folder(&folder).unwrap_err();
        assert!(error.contains("is empty. Connect"), "{error}");
        std::fs::write(folder.join("manifest.json"), b"{}").unwrap();
        assert!(require_backup_folder(&folder).is_ok());
    }

    #[test]
    fn only_the_suggested_folder_is_made() {
        let home = tempfile::tempdir().unwrap();
        let suggested = home.path().join("Documents/Lifeboat/Onshape");
        let chosen = home.path().join("unplugged/Onshape");
        make_suggested(&chosen, &suggested).unwrap();
        assert!(!chosen.exists() && !suggested.exists());
        assert!(require_output_folder(&chosen).is_err());
        make_suggested(&suggested, &suggested).unwrap();
        assert!(require_output_folder(&suggested).is_ok());
        // Again, with files in it: nothing changes.
        std::fs::write(suggested.join("kept"), b"kept").unwrap();
        make_suggested(&suggested, &suggested).unwrap();
        assert!(suggested.join("kept").exists());
    }

    #[test]
    fn a_suggested_folder_that_cannot_be_made_is_named() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("Documents"), b"").unwrap();
        let suggested = home.path().join("Documents").join("Onshape");
        let error = make_suggested(&suggested, &suggested).unwrap_err();
        assert!(error.contains(&suggested.display().to_string()), "{error}");
        assert!(error.ends_with("Choose another folder."), "{error}");
    }

    #[test]
    fn the_drive_is_named_only_for_another_drive() {
        for path in [
            "/Volumes/Backup/Designs",
            "/media/me/Backup",
            "/run/media/me/Backup",
            "/mnt/backup",
            r"\\server\share\Designs",
            r"E:\Designs",
        ] {
            assert!(on_another_drive(path, "C:"), "{path}");
        }
        for path in [
            "/Users/me/Downloads/Designs",
            "/home/me/Designs",
            r"c:\Users\me\Designs",
        ] {
            assert!(!on_another_drive(path, "C:"), "{path}");
        }
        assert_eq!(shown(Path::new(r"\\?\E:\Designs")), r"E:\Designs");
        assert_eq!(shown(Path::new(r"\\?\UNC\server\share")), r"\\server\share");
    }
}
