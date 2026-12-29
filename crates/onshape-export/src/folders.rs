//! Sorting saved files into folders: `<Onshape folder>/<subfolder>/<document>/<file>`, and only
//! `<document>/` for links. The choice, and the folder each document got, are kept beside the
//! progress file, so a later export uses the same folders after a rename or a move in Onshape.
//! The progress file itself does not change, so it works with versions without folders.
use super::*;
use std::borrow::Cow;

/// Where an export puts its files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Folders {
    /// Every file in the output folder. Nothing about folders is read or stored.
    #[default]
    Unused,
    /// The choice stored for the output folder. Without one: folders for a new output folder, and
    /// none for a folder with saved files.
    Stored,
    /// The person's choice, which is stored.
    Chosen(bool),
}
/// The person's choice, or what is stored when they made none.
impl From<Option<bool>> for Folders {
    fn from(choice: Option<bool>) -> Self {
        choice.map_or(Self::Stored, Self::Chosen)
    }
}

/// The progress file that the window and `--all` keep in the output folder.
const STATE_NAME: &str = ".onshape-export-state.json";
const LOG_NAME: &str = "lifeboat-onshape.log";
/// The folders of Onshape together, and then the document's folder, in characters. With the output
/// folder and a file name, most paths stay under the 260 characters of older Windows programs.
const FOLDERS_LENGTH: usize = 80;
const PATH_LENGTH: usize = 130;
const FOLDER_NAME: usize = 40;
const SHORTEST_NAME: usize = 8;
const MAX_LEVELS: usize = 32;

/// The folders of the account's list: their names, and which folder each entry is in.
#[derive(Default)]
pub(crate) struct Tree {
    names: HashMap<String, String>,
    parents: HashMap<String, String>,
}
impl Tree {
    /// Takes what one page of the list says. `folder` is the folder the page lists, if any.
    pub(crate) fn note(&mut self, page: &Value, folder: Option<&str>) {
        let folder = folder.map(str::to_ascii_lowercase);
        for item in page["items"].as_array().into_iter().flatten() {
            let Some(id) = item["id"].as_str().map(str::to_ascii_lowercase) else {
                continue;
            };
            if item["isContainer"] == true {
                let name = item["name"].as_str().unwrap_or("folder");
                self.names.insert(id.clone(), name.to_owned());
            }
            if let Some(folder) = folder.as_ref().filter(|folder| **folder != id) {
                self.parents.entry(id).or_insert_with(|| folder.clone());
            }
        }
    }
    /// Takes over a later reading of the same list.
    pub(crate) fn update(&mut self, newer: Tree) {
        self.names.extend(newer.names);
        self.parents.extend(newer.parents);
    }
    /// The folders around an entry, outermost first.
    fn around(&self, id: &str) -> Vec<&str> {
        let mut around: Vec<&str> = Vec::new();
        let mut at = id;
        while let Some(parent) = self.parents.get(at) {
            if around.len() == MAX_LEVELS || around.contains(&parent.as_str()) {
                break;
            }
            around.push(parent);
            at = parent;
        }
        around.reverse();
        around
    }
}

/// What is kept beside the progress file. Folders are relative to the output folder, with `/`.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Stored {
    sorted: bool,
    /// By `host/document`.
    #[serde(default)]
    documents: BTreeMap<String, String>,
    /// By the id of the Onshape folder.
    #[serde(default)]
    folders: BTreeMap<String, String>,
}

fn state_path(out_dir: &Path, state_file: Option<&Path>) -> PathBuf {
    state_file.map_or_else(|| out_dir.join(STATE_NAME), Path::to_path_buf)
}

fn list_path(out_dir: &Path, state_file: Option<&Path>) -> PathBuf {
    Beside::Folders.path(&state_path(out_dir, state_file))
}

/// None: there is no such file. Some(None): it cannot be read.
fn read(path: &Path) -> Option<Option<Stored>> {
    match std::fs::read(path) {
        Ok(bytes) => Some(serde_json::from_slice(&bytes).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(None),
    }
}

/// Whether an export was saved into this folder before.
fn used(out_dir: &Path, state_file: Option<&Path>) -> bool {
    let state = state_path(out_dir, state_file);
    if [
        resume::journal(&state),
        state,
        out_dir.join(STATE_NAME),
        out_dir.join(LOG_NAME),
    ]
    .iter()
    .any(|path| path.exists())
    {
        return true;
    }
    std::fs::read_dir(out_dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|e| e == "onshape-bundle")
        })
    })
}

/// Whether an export with this choice sorts into folders. Ask before the export writes anything.
pub(crate) fn sorted(choice: Folders, out_dir: &Path, state_file: Option<&Path>) -> bool {
    match choice {
        Folders::Unused => false,
        Folders::Chosen(sorted) => sorted,
        Folders::Stored => match read(&list_path(out_dir, state_file)) {
            Some(stored) => stored.is_some_and(|stored| stored.sorted),
            None => !used(out_dir, state_file),
        },
    }
}

/// Whether an export into this folder sorts its files into folders unless told otherwise. For a
/// window that offers the choice.
pub fn sorts_into_folders(out_dir: &Path) -> bool {
    output_folder(out_dir).is_ok_and(|out_dir| sorted(Folders::Stored, &out_dir, None))
}

/// The name of the file of a tab, without its extension. In the document's own folder the name of
/// the document is left out.
pub(crate) fn stem(own_folder: bool, document: &str, workspace: Option<&str>, tab: &str) -> String {
    match workspace {
        _ if !own_folder => bundle::tab_file_stem(document, workspace, tab),
        None => bundle::safe_name(tab),
        Some(workspace) => bundle::joined_name([bundle::workspace_label(workspace).as_str(), tab]),
    }
}

/// The name of one folder, at most `length` characters.
fn folder_name(name: &str, length: usize) -> String {
    let safe = bundle::safe_name(name);
    if safe.chars().count() <= length {
        return safe;
    }
    bundle::safe_name(&safe.chars().take(length).collect::<String>())
}

fn path_in(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    // One part at a time: Windows long paths do not take a "/".
    path.extend(relative.split('/'));
    path
}

/// The folder of each document, by `host/document`, as the list beside the progress file has it.
/// Only reads.
pub(crate) fn document_folders_in(out_dir: &Path, state_file: &Path) -> BTreeMap<String, String> {
    let stored = read(&list_path(out_dir, Some(state_file))).flatten();
    let mut documents = stored.unwrap_or_default().documents;
    documents.retain(|_, relative| inside(relative));
    documents
}

/// The key of a document in the list of folders.
pub(crate) fn document_key(host: &str, document: &str) -> String {
    format!("{host}/{}", document.to_ascii_lowercase())
}

/// A stored folder must stay inside the output folder.
pub(crate) fn inside(relative: &str) -> bool {
    relative
        .split('/')
        .all(|part| !matches!(part, "" | "." | "..") && !part.contains(['\\', ':']))
}

fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// True when nothing is there, or only an empty folder.
fn free_on_disk(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            meta.is_dir()
                && std::fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
        }
        // Nothing to see there: making the folder gives the reason, if there is one.
        Err(_) => true,
    }
}

/// The folders of one export.
pub(crate) struct Layout {
    root: PathBuf,
    /// Where the list of folders is kept.
    file: PathBuf,
    /// Keys of the names at the top that the export writes itself.
    own: Vec<String>,
    stored: Stored,
    /// Keys of the folders that are taken.
    taken: HashSet<String>,
    pub(crate) tree: Tree,
    /// Folders this run made.
    made: Vec<PathBuf>,
}
impl Layout {
    /// `sorted` is what [`sorted`] said before the run wrote anything.
    pub(crate) fn open(
        choice: Folders,
        sorted: bool,
        out_dir: &Path,
        state_file: Option<&Path>,
    ) -> Result<Self, String> {
        let file = list_path(out_dir, state_file);
        let mut own = vec![name_key::key(LOG_NAME), name_key::key(run_log::FAILED_LIST)];
        let state = state_path(out_dir, state_file);
        if let Some(name) = state.file_name() {
            own.push(name_key::key(&name.to_string_lossy()));
        }
        let mut layout = Self {
            root: out_dir.to_path_buf(),
            file,
            own,
            stored: Stored::default(),
            taken: HashSet::new(),
            tree: Tree::default(),
            made: Vec::new(),
        };
        if choice == Folders::Unused {
            return Ok(layout);
        }
        let found = read(&layout.file);
        // A list that cannot be read is left as it is, unless the person chooses again.
        let keep = match &found {
            Some(Some(_)) => true,
            Some(None) => matches!(choice, Folders::Chosen(_)),
            None => sorted || matches!(choice, Folders::Chosen(_)),
        };
        layout.stored = found.flatten().unwrap_or_default();
        layout.stored.sorted = sorted;
        layout.stored.documents.retain(|_, path| inside(path));
        layout.stored.folders.retain(|_, path| inside(path));
        layout.taken = layout
            .stored
            .documents
            .values()
            .chain(layout.stored.folders.values())
            .map(|path| name_key::key(path))
            .collect();
        if keep {
            layout.store()?;
        }
        Ok(layout)
    }

    fn store(&self) -> Result<(), String> {
        resume::store(Some(&self.file), &self.stored)
    }

    /// The folders of documents that exist, also when this run does not sort.
    pub(crate) fn document_folders(&self) -> Vec<PathBuf> {
        self.stored
            .documents
            .values()
            .map(|relative| path_in(&self.root, relative))
            .filter(|path| is_folder(path))
            .collect()
    }

    /// Whether this saved file is in the folder of its document.
    pub(crate) fn holds(&self, host: &str, document: &str, file: &Path) -> bool {
        let key = document_key(host, document);
        self.stored.documents.get(&key).is_some_and(|relative| {
            file.parent().is_some_and(|parent| {
                parent != self.root && parent.ends_with(path_in(Path::new(""), relative))
            })
        })
    }

    /// The options for the new files of a document: its folder is then the output folder.
    pub(crate) fn options<'a>(
        &mut self,
        opts: &'a Options,
        host: &str,
        document: &str,
        name: &str,
    ) -> Result<Cow<'a, Options>, String> {
        let Some(folder) = self.document_dir(host, document, name)? else {
            return Ok(Cow::Borrowed(opts));
        };
        let mut at = opts.clone();
        at.out_dir = folder;
        at.own_folder = true;
        Ok(Cow::Owned(at))
    }

    /// The folder for the new files of a document, made if it is not there. None when this export
    /// does not sort.
    pub(crate) fn document_dir(
        &mut self,
        host: &str,
        document: &str,
        name: &str,
    ) -> Result<Option<PathBuf>, String> {
        if !self.stored.sorted {
            return Ok(None);
        }
        self.folder(host, &document.to_ascii_lowercase(), name)
            .map(Some)
    }

    /// The folder of a document, made if it is not there.
    fn folder(&mut self, host: &str, document: &str, name: &str) -> Result<PathBuf, String> {
        let key = format!("{host}/{document}");
        let known = self
            .stored
            .documents
            .get(&key)
            .map(|relative| path_in(&self.root, relative))
            // Something else in its place: the document gets another folder.
            .filter(|path| !path.exists() || is_folder(path));
        let path = match known {
            Some(path) => path,
            None => {
                let parent = self.onshape_folder(document);
                let used = parent.chars().count() + 1;
                let relative = self.free(&parent, name, (PATH_LENGTH - used).min(80));
                let path = path_in(&self.root, &relative);
                self.stored.documents.insert(key, relative);
                // Before the folder is made: a stop in between leaves no folder unknown.
                self.store()?;
                path
            }
        };
        // Before the look: without the disk, every folder seems to be missing.
        disk::guard(&path).map_err(bundle::save_error)?;
        if !path.is_dir() {
            self.make(&path).map_err(bundle::save_error)?;
            self.made.push(path.clone());
        }
        Ok(path)
    }

    /// Makes a folder below the output folder. While the export waits for a disk that is away, the
    /// output folder itself is never made again: that would be a folder on another disk.
    fn make(&self, path: &Path) -> std::io::Result<()> {
        let below = path.strip_prefix(&self.root).ok();
        let Some(below) = below.filter(|_| disk::watched()) else {
            return std::fs::create_dir_all(path);
        };
        let mut at = self.root.clone();
        let mut made = Vec::new();
        for part in below.components() {
            at.push(part);
            match std::fs::create_dir(&at) {
                Ok(()) => made.push(at.clone()),
                Err(_) if at.is_dir() => {}
                Err(e) => return Err(e),
            }
        }
        // The disk may have gone in this moment.
        disk::guard(path).inspect_err(|_| {
            for folder in made.iter().rev() {
                let _ = std::fs::remove_dir(folder);
            }
        })
    }

    /// The folder for the Onshape folder a document is in, or empty.
    fn onshape_folder(&mut self, document: &str) -> String {
        let around: Vec<(String, String)> = self
            .tree
            .around(document)
            .into_iter()
            .map(|id| {
                let name = self.tree.names.get(id).map_or("folder", String::as_str);
                (id.to_owned(), name.to_owned())
            })
            .collect();
        let mut relative = String::new();
        for (id, name) in around {
            if let Some(known) = self.stored.folders.get(&id) {
                relative.clone_from(known);
                continue;
            }
            let room = FOLDERS_LENGTH.saturating_sub(relative.chars().count() + 1);
            // Folders deeper than this share the last one that fits.
            if room < SHORTEST_NAME {
                break;
            }
            relative = self.free(&relative, &name, room.min(FOLDER_NAME));
            self.stored.folders.insert(id, relative.clone());
        }
        relative
    }

    /// A folder under `parent` that nothing else has, and takes it.
    fn free(&mut self, parent: &str, name: &str, length: usize) -> String {
        let base = folder_name(name, length);
        let mut candidate = base.clone();
        let mut n = 2;
        loop {
            let relative = match parent {
                "" => candidate.clone(),
                parent => format!("{parent}/{candidate}"),
            };
            let key = name_key::key(&relative);
            // The export's own files, and those beside them such as the lock of the log.
            let ours = parent.is_empty()
                && self.own.iter().any(|own| {
                    key.strip_prefix(own.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                });
            if !ours && !self.taken.contains(&key) && free_on_disk(&path_in(&self.root, &relative))
            {
                self.taken.insert(key);
                return relative;
            }
            candidate = format!("{base} ({n})");
            n += 1;
        }
    }

    /// Removes folders this run made that got no file.
    pub(crate) fn tidy(&self) {
        for made in self.made.iter().rev() {
            let mut at = made.as_path();
            // Fails for a folder that holds anything, and stops there.
            while at != self.root && std::fs::remove_dir(at).is_ok() {
                let Some(parent) = at.parent() else { break };
                at = parent;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(root: &Path) -> Layout {
        Layout::open(Folders::Stored, true, root, Some(&root.join("state"))).unwrap()
    }
    fn relative(root: &Path, path: &Path) -> String {
        path.strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    }
    /// The page of a folder, with these entries: id, name, and whether it is a folder.
    fn page(items: &[(&str, &str, bool)]) -> Value {
        json!({"items": items
            .iter()
            .map(|(id, name, folder)| json!({"id": id, "name": name, "isContainer": folder}))
            .collect::<Vec<_>>()})
    }

    #[test]
    fn equal_names_are_numbered_and_every_document_keeps_its_folder() {
        let root = test_support::tmp_dir("folders-names");
        std::fs::write(root.join("notes"), "mine").unwrap();
        std::fs::create_dir(root.join("Mine")).unwrap();
        std::fs::write(root.join("Mine").join("a"), "mine").unwrap();
        let mut folders = layout(&root);
        for (document, name, expected) in [
            ("1", "Bracket", "Bracket"),
            ("2", "bracket", "bracket (2)"),
            ("3", "notes", "notes (2)"),
            ("4", "Mine", "Mine (2)"),
            ("5", "CON", "_CON"),
            ("6", "a/b..", "a_b"),
            ("7", "lifeboat-onshape.log", "lifeboat-onshape.log (2)"),
            // Only the export's own names are kept free.
            ("8", "state machine", "state machine"),
        ] {
            let path = folders.folder("h", document, name).unwrap();
            assert_eq!(relative(&root, &path), expected);
            std::fs::write(path.join("file"), "x").unwrap();
        }
        // A later run, and a renamed document: the same folder.
        let mut folders = layout(&root);
        let path = folders.folder("h", "2", "Renamed").unwrap();
        assert_eq!(relative(&root, &path), "bracket (2)");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn onshape_folders_are_followed_and_long_paths_are_shortened() {
        let root = test_support::tmp_dir("folders-long");
        let mut folders = layout(&root);
        let long = "n".repeat(120);
        folders.tree.note(&page(&[("a", &long, true)]), None);
        let ids: Vec<String> = (0..10).map(|n| format!("f{n}")).collect();
        let mut parent = "a".to_owned();
        for id in &ids {
            folders
                .tree
                .note(&page(&[(id, &long, true)]), Some(&parent));
            parent.clone_from(id);
        }
        folders
            .tree
            .note(&page(&[("doc", &long, false)]), Some(&parent));
        let path = folders.folder("h", "doc", &long).unwrap();
        let text = relative(&root, &path);
        assert!(text.chars().count() <= PATH_LENGTH, "{text}");
        assert_eq!(text.split('/').next().unwrap(), "n".repeat(FOLDER_NAME));
        assert!(path.is_dir());
        // A folder without a file goes again, and so do the folders around it.
        folders.tidy();
        assert!(!root.join("n".repeat(FOLDER_NAME)).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_that_holds_itself_ends() {
        let mut tree = Tree::default();
        tree.note(&page(&[("b", "B", true)]), Some("a"));
        tree.note(&page(&[("a", "A", true)]), Some("b"));
        assert!(tree.around("a").len() <= 2);
    }

    #[test]
    fn saved_files_from_before_keep_an_output_folder_flat() {
        for name in [STATE_NAME, LOG_NAME, "Old - Part.onshape-bundle"] {
            let root = test_support::tmp_dir("folders-old");
            assert!(sorted(Folders::Stored, &root, None));
            std::fs::write(root.join(name), "[]").unwrap();
            assert!(!sorted(Folders::Stored, &root, None), "{name}");
            assert!(sorted(Folders::Chosen(true), &root, None));
            // The choice is kept from then on.
            Layout::open(Folders::Chosen(true), true, &root, None).unwrap();
            assert!(sorted(Folders::Stored, &root, None));
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn a_stored_folder_cannot_leave_the_output_folder() {
        for bad in ["..", "a/../b", "/a", "a\\b", "C:", ""] {
            assert!(!inside(bad), "{bad}");
        }
        assert!(inside("a/b (2)"));
    }

    #[test]
    fn the_document_name_is_left_out_in_its_own_folder() {
        assert_eq!(stem(false, "Doc", None, "Tab"), "Doc - Tab");
        assert_eq!(stem(true, "Doc", None, "Tab"), "Tab");
        assert_eq!(stem(true, "Doc", Some("w"), "Tab"), "workspace w - Tab");
    }
}
