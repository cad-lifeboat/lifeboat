//! Every file that is kept beside the progress file, `<state><suffix>`. This is the one list of
//! them. The names of the export itself, the rewrite of a moved folder, the folder check,
//! `--verify`, and the overview page all go through it. A new file is added here, and the
//! compiler then asks how each of them treats it.
use super::*;

/// How a list names the saved files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paths {
    /// With their full paths. A moved or copied folder rewrites them.
    Full,
    /// Below the output folder, so they stay right wherever the folder is.
    BelowFolder,
    /// It names no saved files.
    None,
}

macro_rules! beside {
    ($($name:ident => $suffix:literal, $paths:ident;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Beside {
            $($name,)+
        }

        impl Beside {
            pub(crate) const ALL: &'static [Self] = &[$(Self::$name,)+];

            pub(crate) const fn suffix(self) -> &'static str {
                match self {
                    $(Self::$name => $suffix,)+
                }
            }

            pub(crate) const fn paths(self) -> Paths {
                match self {
                    $(Self::$name => Paths::$paths,)+
                }
            }
        }
    };
}

beside! {
    Shapes => ".shapes", Full;
    Definitions => ".definitions", Full;
    Drawings => ".drawings", Full;
    // Parasolid files of shapes.
    Formats => ".formats", Full;
    Configurations => ".configurations", Full;
    Versions => ".versions", Full;
    // Lines, each a JSON document of its own.
    Parts => ".parts", BelowFolder;
    Documents => ".documents", BelowFolder;
    // The folders, not the files in them.
    Folders => ".folders", BelowFolder;
    Names => ".names", None;
    Empty => ".empty", None;
    Limits => ".limits", None;
    Recent => ".recent", None;
    // The tabs of other documents that saved designs use.
    Linked => ".linked", None;
    // A plan of moves, which the moved folder rewrite reads in its own way.
    Rename => ".rename", Full;
    // What the file that is getting its name will be noted as.
    Pending => ".pending", BelowFolder;
    Lock => ".lock", None;
}

impl Beside {
    pub(crate) fn path(self, state_file: &Path) -> PathBuf {
        let mut name = state_file.as_os_str().to_os_string();
        name.push(self.suffix());
        PathBuf::from(name)
    }

    /// The saved files it lists with their sizes. Only reads. Those of [`Beside::Shapes`] are
    /// not among them: a shape counts only until its tab is in the progress file.
    pub(crate) fn files(self, state_file: &Path) -> Vec<SideFile> {
        match self {
            Self::Definitions => definitions::side_files(state_file),
            Self::Drawings => drawing_formats::side_files(state_file),
            Self::Formats => shape_formats::side_files(state_file),
            Self::Configurations => configurations::side_files(state_file),
            Self::Versions => named_versions::side_files(state_file),
            Self::Shapes
            | Self::Parts
            | Self::Documents
            | Self::Folders
            | Self::Names
            | Self::Empty
            | Self::Limits
            | Self::Recent
            | Self::Linked
            | Self::Rename
            | Self::Pending
            | Self::Lock => Vec::new(),
        }
    }

    /// The files it names below the output folder, which the person may change: only their
    /// presence is checked. Only reads.
    pub(crate) fn names(self, state_file: &Path) -> Vec<String> {
        match self {
            Self::Parts => parts::saved_files(state_file)
                .into_iter()
                .map(|csv| csv.file)
                .collect(),
            Self::Documents => document_info::saved_files(state_file),
            Self::Shapes
            | Self::Definitions
            | Self::Drawings
            | Self::Formats
            | Self::Configurations
            | Self::Versions
            | Self::Folders
            | Self::Names
            | Self::Empty
            | Self::Limits
            | Self::Recent
            | Self::Linked
            | Self::Rename
            | Self::Pending
            | Self::Lock => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_other_file_makes_a_name_beside_the_progress_file() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(source).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let test = name == "tests.rs" || name.ends_with("_tests.rs");
            if !name.ends_with(".rs") || test || name == "beside.rs" {
                continue;
            }
            let code = std::fs::read_to_string(entry.path()).unwrap();
            assert!(
                !code.contains(".push(\"."),
                "{name}: add its file to `Beside` and use `Beside::path`"
            );
        }
    }

    #[test]
    fn every_listed_suffix_is_its_own() {
        let suffixes: HashSet<&str> = Beside::ALL.iter().map(|file| file.suffix()).collect();
        assert_eq!(suffixes.len(), Beside::ALL.len());
    }
}
