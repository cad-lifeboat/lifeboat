//! The folder an export saves into: whether it is there, and what to say when it is not.

use std::path::{Component, Path, PathBuf};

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

/// Why nothing is saved into one of the app's own folders.
pub const OWN_FOLDER: &str = "CAD Lifeboat keeps its own settings in this folder, and uninstalling can delete it. Choose another folder.";

/// Refuse a folder that is one of the app's `own`, or inside one. Neither has to exist. This reads
/// the disk, so a network folder can make it wait.
pub fn refuse_own_folder(path: &Path, own: &[PathBuf]) -> Result<(), String> {
    let path = real_path(path, 8).to_string_lossy().into_owned();
    let system = std::env::consts::OS;
    let refused = own
        .iter()
        .any(|own| is_inside(&path, &real_path(own, 8).to_string_lossy(), system));
    if refused {
        Err(OWN_FOLDER.into())
    } else {
        Ok(())
    }
}

/// The path without links and "..", as far as it exists. The rest stays as it is written. `links`
/// limits how many links to missing folders are followed.
fn real_path(path: &Path, links: u8) -> PathBuf {
    // Windows takes ".." away before it looks at links; the other systems do it after.
    let path = if cfg!(windows) {
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    };
    let mut real = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
            }
            Component::Normal(name) => {
                let next = real.join(name);
                real = if let Ok(found) = next.canonicalize() {
                    found
                } else {
                    match next.read_link() {
                        Ok(target) if links > 0 => real_path(&real.join(target), links - 1),
                        _ => next,
                    }
                };
            }
            start => real.push(start),
        }
    }
    real
}

/// Whether `path` is the folder `own` or inside it, by the names alone, as `system` compares them.
fn is_inside(path: &str, own: &str, system: &str) -> bool {
    let (path, own) = (names(path, system), names(own, system));
    !own.is_empty() && path.starts_with(&own)
}

/// The names in a path, in one form for all ways to write the same one. Windows and macOS do not
/// tell capital letters apart. Windows ignores dots and spaces at the end of a name.
fn names(path: &str, system: &str) -> Vec<String> {
    let windows = system == "windows";
    let path = if windows {
        shown(Path::new(&path.replace('/', "\\")))
    } else {
        path.to_owned()
    };
    path.split(if windows { '\\' } else { '/' })
        .map(|name| match system {
            "windows" => name.trim_end_matches(['.', ' ']).to_lowercase(),
            "macos" => name.to_lowercase(),
            _ => name.to_owned(),
        })
        .filter(|name| !name.is_empty())
        .collect()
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
    fn the_same_folder_is_known_in_every_way_to_write_it() {
        let windows = r"C:\Users\me\AppData\Roaming\io.github.cad-lifeboat.lifeboat";
        let mac = "/Users/me/Library/Application Support/io.github.cad-lifeboat.lifeboat";
        let linux = "/home/me/.local/share/io.github.cad-lifeboat.lifeboat";
        for (system, own, path, inside) in [
            ("windows", windows, windows, true),
            (
                "windows",
                windows,
                r"c:\users\ME\appdata\roaming\IO.github.cad-lifeboat.lifeboat\Designs",
                true,
            ),
            (
                "windows",
                windows,
                r"\\?\C:\Users\me\AppData\Roaming\io.github.cad-lifeboat.lifeboat\Designs",
                true,
            ),
            (
                "windows",
                windows,
                "C:/Users/me/AppData/Roaming/io.github.cad-lifeboat.lifeboat./Designs/",
                true,
            ),
            (
                "windows",
                windows,
                r"C:\Users\me\AppData\Roaming\io.github.cad-lifeboat.lifeboat-designs",
                false,
            ),
            ("windows", windows, r"C:\Users\me\AppData\Roaming", false),
            (
                "windows",
                windows,
                r"D:\Users\me\AppData\Roaming\io.github.cad-lifeboat.lifeboat",
                false,
            ),
            (
                "windows",
                r"\\?\UNC\server\home\data",
                r"\\Server\home\data\Designs",
                true,
            ),
            ("macos", mac, mac, true),
            (
                "macos",
                mac,
                "/users/me/library/application support/io.github.cad-lifeboat.lifeboat/Designs",
                true,
            ),
            (
                "macos",
                mac,
                "/Users/me/Library/Application Support/io.github.cad-lifeboat.lifeboat 2",
                false,
            ),
            ("macos", mac, "/Users/me/Library/Application Support", false),
            (
                "linux",
                linux,
                "/home/me/.local/share/io.github.cad-lifeboat.lifeboat//Designs/",
                true,
            ),
            (
                "linux",
                linux,
                "/home/me/.local/share/IO.github.cad-lifeboat.lifeboat",
                false,
            ),
            ("linux", linux, "/home/me/Designs", false),
            // Never everything.
            ("linux", "/", "/home/me/Designs", false),
            ("linux", "", "/home/me/Designs", false),
        ] {
            assert_eq!(is_inside(path, own, system), inside, "{system}: {path}");
        }
    }

    #[test]
    fn nothing_is_saved_into_the_folders_of_the_app() {
        let root = tempfile::tempdir().unwrap();
        // The first is there, and the second is not made yet.
        let own = [root.path().join("data"), root.path().join("cache")];
        std::fs::create_dir_all(own[0].join("made")).unwrap();
        std::fs::create_dir(root.path().join("Designs")).unwrap();
        for path in [
            own[0].clone(),
            own[0].join("made"),
            own[0].join("not made/deeper"),
            own[1].clone(),
            own[1].join("Designs"),
            root.path().join("Designs/../data/made"),
            root.path().join("not made/../cache"),
        ] {
            assert_eq!(
                refuse_own_folder(&path, &own),
                Err(OWN_FOLDER.to_string()),
                "{}",
                path.display()
            );
        }
        for path in [
            root.path().to_path_buf(),
            root.path().join("Designs"),
            root.path().join("data-designs"),
            own[0].join("../Designs"),
            own[1].join("../Designs/new"),
        ] {
            assert_eq!(refuse_own_folder(&path, &own), Ok(()), "{}", path.display());
        }
        #[cfg(any(windows, target_os = "macos"))]
        assert!(refuse_own_folder(&root.path().join("DATA/New"), &own).is_err());
    }

    #[test]
    fn a_link_into_the_folders_of_the_app_is_seen_through() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir as symlink;
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        std::fs::create_dir_all(data.join("made")).unwrap();
        let link = root.path().join("Designs");
        if symlink(data.join("made"), &link).is_err() {
            return; // Windows lets only some accounts make links.
        }
        let own = [data.clone()];
        assert!(refuse_own_folder(&link, &own).is_err());
        assert!(refuse_own_folder(&link.join("new"), &own).is_err());
        // A link to a folder that is not made yet.
        let early = root.path().join("early");
        symlink(data.join("later"), &early).unwrap();
        assert!(refuse_own_folder(&early, &own).is_err());
        // The app's own folder is a link, and the real one is chosen.
        let moved = root.path().join("moved");
        symlink(&data, &moved).unwrap();
        assert!(refuse_own_folder(&data.join("made"), &[moved]).is_err());
        // Two links that name each other end the look.
        let (one, two) = (root.path().join("one"), root.path().join("two"));
        symlink(&two, &one).unwrap();
        symlink(&one, &two).unwrap();
        assert_eq!(refuse_own_folder(&one, &own), Ok(()));
    }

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
