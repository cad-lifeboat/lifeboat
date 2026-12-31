//! A check for maintainers: asks a real account once for each kind of request, and says whether
//! the answers are what this app reads. `docs/account-check.md` describes it.
//!
//! It only reads. It never says a name, an id, an address, or anything else from the account: only
//! the names of fields that this app reads, HTTP statuses, and numbers about limits.
//!
//! The kinds are a table: [`FINDERS`] also find the examples, and [`KINDS`] use them. A new kind
//! is one more row there.
use super::*;
use fetch::LIMIT_REACHED;
use std::cell::RefCell;
use std::io::{Read, Seek};

/// Pages of the list that are read. One should have a folder and a document of a company.
const PAGES: usize = 3;
/// Documents whose tabs are listed, to find one tab of each type.
const DOCUMENTS: usize = 12;
/// Of those, the ones asked for their named versions, until one has some.
const VERSIONED: usize = 5;
/// Part Studios asked for their parts, until one has some.
const STUDIOS: usize = 5;

#[derive(Clone, Copy)]
enum Type {
    Text,
    Number,
    Truth,
    List,
    Object,
    Any,
}
impl Type {
    fn fits(self, value: &Value) -> bool {
        match self {
            Self::Text => value.is_string(),
            Self::Number => value.is_number(),
            Self::Truth => value.is_boolean(),
            Self::List => value.is_array(),
            Self::Object => value.is_object(),
            Self::Any => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Need {
    /// Wherever the thing it belongs to is.
    Every,
    /// In one of the rows, when there are any.
    One,
    /// Not needed. It is only said when no row has it.
    No,
}

/// A field that this app reads. `a[]` is each row of the list `a`, `a?` is `a` or what it would be
/// in, and `a|b` is the first of the two that is there. An empty path is the answer itself.
struct Field(&'static str, Type, Need);

const fn every(path: &'static str, kind: Type) -> Field {
    Field(path, kind, Need::Every)
}
const fn one(path: &'static str, kind: Type) -> Field {
    Field(path, kind, Need::One)
}
const fn maybe(path: &'static str, kind: Type) -> Field {
    Field(path, kind, Need::No)
}

static NOTHING: Value = Value::Null;

/// What is at a path, once for each row on the way. Null where it is missing.
fn values<'a>(from: &'a Value, path: &str) -> Vec<&'a Value> {
    if path.is_empty() {
        return vec![from];
    }
    let (step, rest) = path.split_once('.').unwrap_or((path, ""));
    if let Some(key) = step.strip_suffix('?') {
        let inner = &from[key];
        return values(if inner.is_null() { from } else { inner }, rest);
    }
    let (key, rows) = match step.strip_suffix("[]") {
        Some(key) => (key, true),
        None => (step, false),
    };
    let next = if key.is_empty() {
        from
    } else {
        let mut found = key.split('|').map(|key| &from[key]);
        found.find(|value| !value.is_null()).unwrap_or(&NOTHING)
    };
    if !rows {
        return values(next, rest);
    }
    let rows = next.as_array().into_iter().flatten();
    rows.flat_map(|row| values(row, rest)).collect()
}

/// How a path is written in the report.
fn shown(path: &str) -> String {
    if path.is_empty() {
        return "the whole answer".into();
    }
    path.replace('?', "").replace('|', " or ")
}

#[derive(Default)]
struct Compared {
    missing: Vec<String>,
    /// Of another type.
    other: Vec<String>,
    /// Not needed, and in no row.
    unseen: Vec<String>,
}
impl Compared {
    fn right(&self) -> bool {
        self.missing.is_empty() && self.other.is_empty()
    }
}

fn compare(answer: &Value, fields: &[Field]) -> Compared {
    let mut compared = Compared::default();
    for Field(path, kind, need) in fields {
        let all = values(answer, path);
        let there = all.iter().filter(|value| !value.is_null()).count();
        if all.iter().any(|v| !v.is_null() && !kind.fits(v)) {
            compared.other.push(shown(path));
        } else if *need == Need::Every && there < all.len() {
            compared.missing.push(shown(path));
        } else if there == 0 && !all.is_empty() {
            match need {
                Need::No => compared.unseen.push(shown(path)),
                _ => compared.missing.push(shown(path)),
            }
        }
    }
    compared
}

/// What a kind is asked for with.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    /// The account itself.
    Account,
    Folder,
    Document,
    PartStudio,
    Assembly,
    Drawing,
    File,
    FeatureStudio,
    VariableStudio,
    Version,
    VersionPartStudio,
    VersionAssembly,
    VersionDrawing,
    VersionFile,
}

fn tab_type(tab: &Value, version: bool) -> Option<Of> {
    let now_or_then = |now, then| Some(if version { then } else { now });
    if drawing::is_drawing(tab) {
        return now_or_then(Of::Drawing, Of::VersionDrawing);
    }
    match tab["elementType"].as_str()? {
        "PARTSTUDIO" => now_or_then(Of::PartStudio, Of::VersionPartStudio),
        "ASSEMBLY" => now_or_then(Of::Assembly, Of::VersionAssembly),
        "BLOB" => now_or_then(Of::File, Of::VersionFile),
        // A version asks for these in the same way as the current state.
        "FEATURESTUDIO" if !version => Some(Of::FeatureStudio),
        "VARIABLESTUDIO" if !version => Some(Of::VariableStudio),
        _ => None,
    }
}

/// Where an example is: ids that go into addresses and nowhere else.
#[derive(Clone, Default)]
struct Place {
    document: String,
    workspace: String,
    version: String,
    revision: String,
    tab: String,
}
impl Place {
    fn fill(&self, path: &str) -> String {
        path.replace("{d}", &self.document)
            .replace("{w}", &self.workspace)
            .replace("{v}", &self.version)
            .replace("{m}", &self.revision)
            .replace("{e}", &self.tab)
    }
}

#[derive(Default)]
struct Examples {
    places: HashMap<Of, Place>,
    /// A configuration of the Part Studio, and whether it is known not to be the default one.
    configuration: Option<(String, bool)>,
    /// The answer about the configurations was one.
    choices_read: bool,
    /// What tells the shape of the Part Studio from another.
    shape: Option<String>,
    features: Vec<Value>,
}

type Body = fn(&Examples) -> Option<Value>;
/// Whether a file is what it should be: what to say about it, or what is wrong.
type Right = fn(&mut std::fs::File, &mut Examples) -> Result<Option<&'static str>, &'static str>;

enum Ask {
    /// One answer as JSON.
    Json {
        path: &'static str,
        query: &'static str,
        /// Sent with POST. None: GET.
        body: Option<Body>,
        fields: &'static [Field],
        /// Keeps what a later kind is asked for with.
        keep: Option<fn(&Value, &mut Examples)>,
    },
    /// A file that Onshape makes, waits for, and hands out.
    Made {
        path: &'static str,
        body: Body,
        /// More than one file is wrong.
        single: bool,
        right: Right,
    },
    /// A file as it was uploaded.
    Uploaded { path: &'static str },
}

struct Row {
    name: &'static str,
    of: Of,
    ask: Ask,
    /// Onshape gives out only few of these: only with `--with-history`.
    slow: bool,
}

const fn json(
    name: &'static str,
    of: Of,
    path: &'static str,
    query: &'static str,
    fields: &'static [Field],
) -> Row {
    Row {
        name,
        of,
        ask: Ask::Json {
            path,
            query,
            body: None,
            fields,
            keep: None,
        },
        slow: false,
    }
}
const fn made(
    name: &'static str,
    of: Of,
    path: &'static str,
    body: Body,
    single: bool,
    right: Right,
) -> Row {
    Row {
        name,
        of,
        ask: Ask::Made {
            path,
            body,
            single,
            right,
        },
        slow: false,
    }
}

use Type::{Any, List, Number, Object, Text, Truth};

const LISTED: &[Field] = &[
    every("items", List),
    every("items[].id", Text),
    maybe("items[].isContainer", Truth),
    maybe("items[].trash", Truth),
    maybe("next", Text),
];
/// The entries that are not folders.
const LISTED_DOCUMENTS: &[Field] = &[
    every("items[].name", Text),
    one("items[].defaultWorkspace.id", Text),
    one("items[].owner.id", Text),
    one("items[].owner.type", Number),
    one("items[].createdAt", Text),
    one("items[].modifiedAt", Text),
];
const TABS_READ: &[Field] = &[
    every("", List),
    every("[].id", Text),
    every("[].name", Text),
    every("[].elementType", Text),
    maybe("[].dataType", Text),
    one("[].microversionId", Text),
];
const REVISION_READ: &[Field] = &[every("microversion", Text)];
const LIST_PATH: &str = "/documents";
const TABS_PATH: &str = "/documents/d/{d}/m/{m}/elements";

static SIGN_IN: Row = json(
    "sign-in",
    Of::Account,
    fetch::SESSION,
    "",
    &[every("id", Text), maybe("name", Text)],
);
static DOCUMENT_LIST: Row = json("document list", Of::Account, LIST_PATH, "", LISTED);
/// Read from the document list, without a request of its own.
static COMPANY: Row = json(
    "documents of a company or school",
    Of::Account,
    LIST_PATH,
    "",
    &[
        every("items[].id", Text),
        every("items[].owner.id", Text),
        one("items[].defaultWorkspace.id", Text),
    ],
);
static FOLDER: Row = json("documents in a folder", Of::Folder, LIST_PATH, "", LISTED);
static REVISION: Row = json(
    "revision of a document",
    Of::Document,
    "/documents/d/{d}/w/{w}/currentmicroversion",
    "",
    REVISION_READ,
);
static TABS: Row = json("tabs", Of::Document, TABS_PATH, "", TABS_READ);
static VERSIONS: Row = json(
    "named versions",
    Of::Document,
    "/documents/d/{d}/versions",
    "",
    &[
        every("", List),
        every("[].id", Text),
        every("[].name", Text),
        one("[].createdAt", Text),
        one("[].microversion", Text),
        maybe("[].description", Text),
        maybe("[].creator.name", Text),
        maybe("[].modifiedAt", Any),
        maybe("[].parent", Any),
    ],
);
static VERSION_REVISION: Row = json(
    "revision of a named version",
    Of::Version,
    "/documents/d/{d}/v/{v}/currentmicroversion",
    "",
    REVISION_READ,
);
static VERSION_TABS: Row = json(
    "tabs of a named version",
    Of::Version,
    TABS_PATH,
    "",
    TABS_READ,
);
static PARTS: Row = json(
    "parts of a Part Studio",
    Of::PartStudio,
    "/parts/d/{d}/m/{m}/e/{e}",
    "includeSurfaces=true",
    &[
        every("", List),
        every("[].partId", Text),
        every("[].name", Text),
        maybe("[].partNumber", Text),
        maybe("[].description", Text),
        maybe("[].revision", Text),
        maybe("[].material", Any),
        maybe("[].vendor", Text),
        maybe("[].project", Text),
        maybe("[].productLine", Text),
        maybe("[].title1", Text),
        maybe("[].title2", Text),
        maybe("[].title3", Text),
        maybe("[].customProperties", Object),
    ],
);

/// The kinds that the examples are found with. [`Check::find`] says when each is asked for.
static FINDERS: [&Row; 10] = [
    &SIGN_IN,
    &DOCUMENT_LIST,
    &COMPANY,
    &FOLDER,
    &REVISION,
    &TABS,
    &VERSIONS,
    &VERSION_REVISION,
    &VERSION_TABS,
    &PARTS,
];

/// All other kinds, in the order in which they are asked for.
static KINDS: &[Row] = &[
    json(
        "document details",
        Of::Document,
        "/documents/{d}",
        "",
        &[
            every("name", Text),
            one("createdAt", Text),
            one("modifiedAt", Text),
            one("owner.name", Text),
            one("defaultWorkspace.id", Text),
            maybe("defaultWorkspace.name", Text),
            maybe("description", Text),
            maybe("tags", List),
            maybe("documentLabels", List),
            maybe("public", Truth),
            maybe("trash", Truth),
            maybe("documentType", Any),
            maybe("sizeBytes", Number),
            maybe("parentId", Text),
            maybe("createdBy.name", Text),
            maybe("modifiedBy.name", Text),
        ],
    ),
    json(
        "workspaces",
        Of::Document,
        "/documents/d/{d}/workspaces",
        "",
        &[
            every("", List),
            every("[].id", Text),
            every("[].name", Text),
        ],
    ),
    json(
        "list of parts and mates of an assembly",
        Of::Assembly,
        "/assemblies/d/{d}/m/{m}/e/{e}",
        definitions::QUERY,
        &[
            every("rootAssembly", Object),
            every("rootAssembly.instances", List),
            one("rootAssembly.instances[].documentId", Text),
            one("rootAssembly.instances[].elementId", Text),
            one("rootAssembly.instances[].documentMicroversion", Text),
            maybe("subAssemblies", List),
            maybe("subAssemblies[].instances", List),
        ],
    ),
    json(
        "parts list of an assembly",
        Of::Assembly,
        "/assemblies/d/{d}/m/{m}/e/{e}/bom",
        parts::BOM_QUERY,
        &[
            every("bomTable?.rows|items", List),
            one("bomTable?.headers", List),
            one("bomTable?.headers[].id", Text),
            one("bomTable?.headers[].name", Text),
            maybe("bomTable?.headers[].propertyName", Text),
            maybe("bomTable?.rows|items[].headerIdToValue", Object),
        ],
    ),
    json(
        "part properties",
        Of::PartStudio,
        "/metadata/d/{d}/m/{m}/e/{e}/p",
        "",
        &[
            every("items", List),
            one("items[].partId", Text),
            one("items[].properties", List),
            one("items[].properties[].name", Text),
            one("items[].properties[].value", Any),
        ],
    ),
    Row {
        name: "configuration choices",
        of: Of::PartStudio,
        ask: Ask::Json {
            path: "/elements/d/{d}/m/{m}/e/{e}/configuration",
            query: "",
            body: None,
            fields: &[
                every("configurationParameters", List),
                one("configurationParameters[].btType|typeName", Text),
                one("configurationParameters[].message?.parameterId", Text),
                maybe("configurationParameters[].message?.parameterName", Text),
                maybe("configurationParameters[].message?.defaultValue", Any),
                maybe("configurationParameters[].message?.options", List),
                one(
                    "configurationParameters[].message?.options[].message?.option",
                    Text,
                ),
                maybe(
                    "configurationParameters[].message?.options[].message?.optionName",
                    Text,
                ),
            ],
            keep: Some(|answer, examples| {
                examples.choices_read = answer["configurationParameters"].is_array();
                examples.configuration = configurations::one_choice(answer);
            }),
        },
        slow: false,
    },
    json(
        "variables of a Part Studio",
        Of::PartStudio,
        "/variables/d/{d}/w/{w}/e/{e}/variables",
        "includeValuesAndReferencedVariables=true",
        &[every("", Any)],
    ),
    json(
        "Feature Studio",
        Of::FeatureStudio,
        "/featurestudios/d/{d}/m/{m}/e/{e}",
        "",
        &[every("contents", Text)],
    ),
    json(
        "Variable Studio",
        Of::VariableStudio,
        "/variables/d/{d}/w/{w}/e/{e}/variables",
        "",
        &[every("", Any)],
    ),
    Row {
        name: "uploaded file",
        of: Of::File,
        ask: Ask::Uploaded {
            path: "/blobelements/d/{d}/w/{w}/e/{e}",
        },
        slow: false,
    },
    made(
        "STEP of a Part Studio",
        Of::PartStudio,
        "/partstudios/d/{d}/w/{w}/e/{e}/export/step",
        |_| Some(bundle::step_request()),
        true,
        |file, examples| {
            examples.shape = configurations::shape_of(file);
            step(file)
        },
    ),
    made(
        "STEP of a configuration",
        Of::PartStudio,
        "/partstudios/d/{d}/w/{w}/e/{e}/export/step",
        |examples| {
            let mut body = bundle::step_request();
            body["configuration"] = json!(examples.configuration.as_ref()?.0);
            Some(body)
        },
        true,
        |file, examples| {
            step(file)?;
            let known = examples.configuration.as_ref().is_some_and(|c| c.1);
            if known && examples.shape.is_some() && configurations::shape_of(file) == examples.shape
            {
                return Err("the shape is the same as without the configuration");
            }
            Ok(None)
        },
    ),
    made(
        "Parasolid of a Part Studio",
        Of::PartStudio,
        "/partstudios/d/{d}/w/{w}/e/{e}/translations",
        |_| Some(shape_formats::request()),
        false,
        parasolid,
    ),
    made(
        "STEP of an assembly",
        Of::Assembly,
        "/assemblies/d/{d}/w/{w}/e/{e}/translations",
        |_| Some(assembly::step_request()),
        true,
        |file, _| step(file),
    ),
    made(
        "Parasolid of an assembly",
        Of::Assembly,
        "/assemblies/d/{d}/w/{w}/e/{e}/translations",
        |_| Some(shape_formats::request()),
        false,
        parasolid,
    ),
    made(
        "PDF of a drawing",
        Of::Drawing,
        "/drawings/d/{d}/w/{w}/e/{e}/translations",
        |_| Some(drawing::request("PDF")),
        true,
        pdf,
    ),
    made(
        "DWG of a drawing",
        Of::Drawing,
        "/drawings/d/{d}/w/{w}/e/{e}/translations",
        |_| Some(drawing::request("DWG")),
        false,
        drawing_file,
    ),
    made(
        "DXF of a drawing",
        Of::Drawing,
        "/drawings/d/{d}/w/{w}/e/{e}/translations",
        |_| Some(drawing::request("DXF")),
        false,
        drawing_file,
    ),
    made(
        "STEP of a Part Studio of a named version",
        Of::VersionPartStudio,
        "/partstudios/d/{d}/v/{v}/e/{e}/export/step",
        |_| Some(bundle::step_request()),
        true,
        |file, _| step(file),
    ),
    made(
        "STEP of an assembly of a named version",
        Of::VersionAssembly,
        "/assemblies/d/{d}/v/{v}/e/{e}/translations",
        |_| Some(assembly::step_request()),
        true,
        |file, _| step(file),
    ),
    made(
        "PDF of a drawing of a named version",
        Of::VersionDrawing,
        "/drawings/d/{d}/v/{v}/e/{e}/translations",
        |_| Some(drawing::request("PDF")),
        true,
        pdf,
    ),
    Row {
        name: "uploaded file of a named version",
        of: Of::VersionFile,
        ask: Ask::Uploaded {
            path: "/blobelements/d/{d}/v/{v}/e/{e}",
        },
        slow: false,
    },
    Row {
        name: "feature list",
        of: Of::PartStudio,
        ask: Ask::Json {
            path: "/partstudios/d/{d}/m/{m}/e/{e}/features",
            query: history_savings::FEATURES_QUERY,
            body: None,
            fields: &[
                every("features", List),
                one("features[].featureType", Text),
                one("features[].featureId", Text),
                every("serializationVersion", Text),
                maybe("features[].suppressed", Truth),
                maybe("features[].parameters", List),
                maybe("imports", List),
                maybe("isComplete", Truth),
            ],
            keep: Some(|answer, examples| {
                examples.features = answer["features"].as_array().cloned().unwrap_or_default();
            }),
        },
        slow: true,
    },
    Row {
        name: "faces and edges",
        of: Of::PartStudio,
        ask: Ask::Json {
            path: "/partstudios/d/{d}/m/{m}/e/{e}/featurescript",
            query: "",
            body: Some(|examples| {
                Some(json!({"script": bundle::script(&examples.features), "queries": {}}))
            }),
            fields: &[every("result", Any)],
            keep: None,
        },
        slow: true,
    },
    Row {
        name: "body details",
        of: Of::PartStudio,
        ask: Ask::Json {
            path: "/partstudios/d/{d}/m/{m}/e/{e}/bodydetails",
            query: "rollbackBarIndex={n}&includeGeometricData=true",
            body: None,
            fields: &[every("", Any)],
            keep: None,
        },
        slow: true,
    },
    Row {
        name: "sketches",
        of: Of::PartStudio,
        ask: Ask::Json {
            path: "/partstudios/d/{d}/m/{m}/e/{e}/sketches",
            query: "",
            body: None,
            fields: &[every("", Any)],
            keep: None,
        },
        slow: true,
    },
];

fn step(file: &mut std::fs::File) -> Result<Option<&'static str>, &'static str> {
    if verify::whole_step(file) {
        Ok(None)
    } else {
        Err("the file is not a whole STEP file")
    }
}
fn pdf(file: &mut std::fs::File, _: &mut Examples) -> Result<Option<&'static str>, &'static str> {
    if drawing::valid_pdf(file) {
        Ok(None)
    } else {
        Err("the file is not a whole PDF file")
    }
}
fn start(file: &mut std::fs::File) -> Vec<u8> {
    let mut start = Vec::new();
    // What cannot be read is not the start of any known file.
    if file.rewind().is_ok() {
        let _ = file.take(65_536).read_to_end(&mut start);
    }
    start
}
fn drawing_file(
    file: &mut std::fs::File,
    _: &mut Examples,
) -> Result<Option<&'static str>, &'static str> {
    match drawing_formats::content(&start(file)) {
        Some("zip") => Ok(Some("the file is a ZIP")),
        Some("dwg") => Ok(Some("the file is a DWG")),
        Some(_) => Ok(Some("the file is a DXF")),
        None => Err("the file is not a DWG, a DXF, or a ZIP"),
    }
}
fn parasolid(
    file: &mut std::fs::File,
    _: &mut Examples,
) -> Result<Option<&'static str>, &'static str> {
    match shape_formats::content(&start(file)) {
        Some("zip") => Ok(Some("the file is a ZIP")),
        Some(_) => Ok(Some("the file is Parasolid text")),
        None => Err("the file is not Parasolid text or a ZIP"),
    }
}

/// What the last request met, and which requests must not be sent again.
#[derive(Default)]
struct Seen {
    status: Option<u16>,
    /// What Onshape stated about the limit.
    wait: Option<Duration>,
    left: Option<u64>,
    refused: bool,
    /// Who is signed in, as Onshape said it.
    session: String,
    /// Refused kinds of request, and until when. None: for the rest of the check.
    held: HashMap<String, Option<SystemTime>>,
    /// Waits that Onshape stated to an export with this folder, or that it planned. Only read.
    limits: limits::Limits,
}

/// The kind of a request. A version counts as the same kind as the current state, to be safe.
fn family(group: &str) -> String {
    group.replace("/v/*", "/w/*")
}

/// Between the request code of the export and the browser: a refusal is not tried again.
struct Once<'a> {
    inner: &'a mut dyn Transport,
    seen: &'a RefCell<Seen>,
    clock: &'a dyn Clock,
}
impl Once<'_> {
    fn group(origin: &str, path: &str) -> String {
        let host = origin.strip_prefix("https://").unwrap_or(origin);
        format!("{host}{}", fetch::endpoint_group(path))
    }
    fn before(&self, origin: &str, path: &str) -> Result<(), String> {
        let now = self.clock.now();
        let group = Self::group(origin, path);
        let kind = family(&group);
        let mut seen = self.seen.borrow_mut();
        let seen = &mut *seen;
        (seen.status, seen.wait, seen.left) = (None, None, None);
        for group in [&group, &kind] {
            if seen.limits.restore(group, now).is_some() {
                if let Some(due) = seen.limits.due(group).filter(|due| *due > now) {
                    seen.held.insert(kind.clone(), Some(due));
                }
            }
            // What Onshape said to an export holds here too. A refusal in this check without a time
            // still holds to the end.
            if let Some(until) = seen.limits.rest(group, now) {
                let held = seen.held.entry(kind.clone()).or_insert(Some(until));
                *held = held.map(|known| known.max(until));
            }
        }
        let wait = match seen.held.get(&kind) {
            None => return Ok(()),
            Some(None) => None,
            Some(Some(until)) => match until.duration_since(now) {
                Ok(left) if !left.is_zero() => Some(left),
                _ => return Ok(()),
            },
        };
        (seen.wait, seen.refused) = (wait, true);
        Err(format!("{LIMIT_REACHED}held"))
    }
    fn after(
        &self,
        origin: &str,
        path: &str,
        result: Result<Response, String>,
    ) -> Result<Response, String> {
        let r = result?;
        let now = self.clock.now();
        let stated = fetch::raw_retry_after(r.retry_after.as_deref(), now);
        let mut seen = self.seen.borrow_mut();
        seen.status = (r.status != 0).then_some(r.status);
        seen.left = r.remaining;
        if path == fetch::SESSION && (200..300).contains(&r.status) {
            seen.session.clone_from(&r.text);
        }
        let over = r.status == 429
            || (400..500).contains(&r.status) && fetch::limit_message(&r.text)
            || (500..600).contains(&r.status) && stated.is_some();
        // About the session, these two only mean that nobody is signed in yet.
        let no_access = r.status == 402 || matches!(r.status, 401 | 403) && path != fetch::SESSION;
        if !over && !no_access {
            return Ok(r);
        }
        (seen.wait, seen.refused) = (stated, true);
        if over {
            let until = stated.and_then(|wait| now.checked_add(wait));
            seen.held.insert(family(&Self::group(origin, path)), until);
        }
        Err(format!("{LIMIT_REACHED}refused"))
    }
}
impl Transport for Once<'_> {
    fn download_origin(
        &mut self,
        origin: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        self.before(origin, path)?;
        let result = self.inner.download_origin(origin, path, output);
        self.after(origin, path, result)
    }
    fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        self.inner.set_cancel(cancel);
    }
    fn alive(&mut self) -> bool {
        self.inner.alive()
    }
    fn restart(&mut self) -> Result<(), String> {
        self.inner.restart()
    }
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        self.inner.navigate(origin)
    }
    fn call_origin(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.before(origin, path)?;
        let result = self
            .inner
            .call_origin(origin, method, path, query, body, binary);
        self.after(origin, path, result)
    }
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.call_origin("", method, path, query, body, binary)
    }
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Outcome {
    NotThere,
    Right,
    /// No example, because what should have found one did not work.
    NotAsked,
    Different,
    Refused,
}

/// What is said about one kind.
struct Line {
    name: &'static str,
    outcome: Outcome,
    status: Option<u16>,
    wait: Option<Duration>,
    left: Option<u64>,
    compared: Compared,
    note: Option<&'static str>,
}
impl Line {
    fn new(name: &'static str, outcome: Outcome) -> Self {
        Self {
            name,
            outcome,
            status: None,
            wait: None,
            left: None,
            compared: Compared::default(),
            note: None,
        }
    }
    fn different(&mut self, note: &'static str) {
        (self.outcome, self.note) = (Outcome::Different, Some(note));
    }
    fn add(&mut self, compared: Compared) {
        if !compared.right() {
            self.outcome = Outcome::Different;
        }
        self.compared.missing.extend(compared.missing);
        self.compared.other.extend(compared.other);
        self.compared.unseen.extend(compared.unseen);
    }
    fn text(&self) -> String {
        let mut text = format!(
            "{}: {}",
            self.name,
            match self.outcome {
                Outcome::NotThere => "not there",
                Outcome::Right => "OK",
                Outcome::NotAsked => "not asked, because no example was found",
                Outcome::Different => "different than expected",
                Outcome::Refused => "refused",
            }
        );
        if let Some(status) = self.status {
            text += &format!(", HTTP {status}");
        }
        if let Some(wait) = self.wait {
            text += &format!(", Onshape's limit: wait {} s", wait.as_secs());
        }
        if let Some(left) = self.left {
            text += &format!(", requests of this kind left: {left}");
        }
        for (what, fields) in [
            ("missing", &self.compared.missing),
            ("of another type", &self.compared.other),
            ("not needed and not seen", &self.compared.unseen),
        ] {
            if !fields.is_empty() {
                text += &format!("; {what}: {}", fields.join(", "));
            }
        }
        if let Some(note) = self.note {
            text += &format!("; {note}");
        }
        text
    }
}

/// An answer that came.
#[derive(Default)]
struct Came {
    answer: Value,
    compared: Compared,
    note: Option<&'static str>,
    /// What is wrong beside the fields.
    wrong: Option<&'static str>,
}
fn wrong(what: &'static str) -> Came {
    Came {
        wrong: Some(what),
        ..Came::default()
    }
}

/// Start of an error about this computer's disk. It ends the check.
const DISK: &str = "DISK: ";
fn disk_error(error: impl std::fmt::Display) -> String {
    format!("{DISK}{}", bundle::save_error(error))
}
const NOT_JSON: &str = "the answer is not JSON";

/// The folder below the output folder that the files go to. Each file is removed right after it
/// was looked at, so the folder is empty when it goes.
struct Scratch(PathBuf);
impl Scratch {
    fn new(out: &Path) -> Result<Self, String> {
        for n in 0..1000 {
            let path = out.join(format!("lifeboat-check-{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(bundle::save_error(e)),
            }
        }
        Err("Could not make a temporary folder in the output folder.".into())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.0);
    }
}

struct Check<'a, 'f> {
    f: Fetcher<'f>,
    seen: &'a RefCell<Seen>,
    say: &'a dyn Fn(&str),
    scratch: &'a Scratch,
    examples: Examples,
    /// Part Studios that may have parts.
    studios: Vec<(Of, Place)>,
    /// What the finders met so far. Each may be asked more than once.
    found: Vec<Line>,
    /// A finder did not work, so an example that is missing may be there after all.
    unclear: bool,
    /// Kinds that are not as expected.
    wrong: usize,
}
impl Check<'_, '_> {
    fn finish(&mut self, line: &Line) {
        self.wrong += usize::from(line.outcome > Outcome::Right);
        (self.say)(&line.text());
    }

    /// Takes in what a finder met.
    fn note(&mut self, line: Line) {
        self.unclear |= line.outcome != Outcome::Right;
        match self.found.iter_mut().find(|known| known.name == line.name) {
            None => self.found.push(line),
            Some(known) if known.outcome >= line.outcome => {
                let unseen = &mut known.compared.unseen;
                unseen.retain(|field| line.compared.unseen.contains(field));
            }
            Some(known) => *known = line,
        }
    }

    fn no_example(&self, name: &'static str) -> Line {
        Line::new(
            name,
            if self.unclear {
                Outcome::NotAsked
            } else {
                Outcome::NotThere
            },
        )
    }

    /// Asks for one kind. An error ends the check.
    fn ask(&mut self, row: &Row, at: &Place, query: Option<&str>) -> Result<(Line, Value), String> {
        // A refusal ends its kind, also for another document.
        let mut known = self.found.iter();
        if known.any(|line| line.name == row.name && line.outcome == Outcome::Refused) {
            return Ok((Line::new(row.name, Outcome::Refused), Value::Null));
        }
        {
            let mut seen = self.seen.borrow_mut();
            (seen.status, seen.wait, seen.left, seen.refused) = (None, None, None, false);
        }
        let came = match &row.ask {
            Ask::Json {
                path,
                query: usual,
                body,
                fields,
                keep,
            } => self.json(
                &at.fill(path),
                // After the last step.
                &query
                    .unwrap_or(usual)
                    .replace("{n}", &self.examples.features.len().to_string()),
                body.and_then(|body| body(&self.examples)),
                fields,
                *keep,
            ),
            Ask::Made {
                path,
                body,
                single,
                right,
            } => match body(&self.examples) {
                Some(body) => self.made(at, &at.fill(path), body, *single, *right),
                // The Part Studio has no choice, or its choices could not be read.
                None => {
                    let outcome = if self.examples.choices_read {
                        Outcome::NotThere
                    } else {
                        Outcome::NotAsked
                    };
                    return Ok((Line::new(row.name, outcome), Value::Null));
                }
            },
            Ask::Uploaded { path } => self.uploaded(&at.fill(path)),
        };
        self.settle(row.name, came)
    }

    fn settle(
        &mut self,
        name: &'static str,
        came: Result<Came, String>,
    ) -> Result<(Line, Value), String> {
        let mut line = Line::new(name, Outcome::Right);
        {
            let seen = self.seen.borrow();
            (line.status, line.wait, line.left) = (seen.status, seen.wait, seen.left);
        }
        // Never the text of the error: it can name the account or a design.
        let error = match came {
            Ok(came) => {
                line.add(came.compared);
                line.note = came.note;
                if let Some(wrong) = came.wrong {
                    line.different(wrong);
                }
                return Ok((line, came.answer));
            }
            Err(error) => error,
        };
        self.f.check()?;
        if let Some(error) = error.strip_prefix(DISK) {
            return Err(error.to_owned());
        }
        if fetch::browser_gone(&error) {
            return Err("The browser window was closed, so the check ended.".into());
        }
        let refused = self.seen.borrow().refused;
        if refused || error.starts_with(LIMIT_REACHED) {
            line.outcome = Outcome::Refused;
            line.note = match (refused, line.status) {
                (true, None) => Some("not sent: an earlier refusal or a planned wait still holds"),
                (true, _) => None,
                (false, _) => Some("Onshape's limit is reached or nearly reached"),
            };
        } else if error == fetch::TRANSLATION_TIMED_OUT {
            line.different("the file was not ready after 10 minutes");
        } else {
            match line.status {
                None => line.different("no answer"),
                Some(200..=299) => line.different("the answer could not be read"),
                Some(_) => line.outcome = Outcome::Different,
            }
        }
        Ok((line, Value::Null))
    }

    fn json(
        &mut self,
        path: &str,
        query: &str,
        body: Option<Value>,
        fields: &[Field],
        keep: Option<fn(&Value, &mut Examples)>,
    ) -> Result<Came, String> {
        let method = if body.is_some() { "POST" } else { "GET" };
        let text = self.f.text(method, path, query, body)?;
        let Ok(answer) = serde_json::from_str::<Value>(&text) else {
            return Ok(wrong(NOT_JSON));
        };
        if let Some(keep) = keep {
            keep(&answer, &mut self.examples);
        }
        Ok(Came {
            compared: compare(&answer, fields),
            answer,
            ..Came::default()
        })
    }

    fn made(
        &mut self,
        at: &Place,
        path: &str,
        body: Value,
        single: bool,
        right: Right,
    ) -> Result<Came, String> {
        let text = self.f.text("POST", path, "", Some(body))?;
        let Ok(job) = serde_json::from_str::<Value>(&text) else {
            return Ok(wrong(NOT_JSON));
        };
        let waits = job["requestState"] == "ACTIVE";
        let mut compared = compare(&job, &[every("requestState", Text)]);
        if waits {
            compared = compare(&job, &[every("requestState", Text), every("id", Text)]);
        }
        if !compared.right() {
            return Ok(Came {
                compared,
                ..Came::default()
            });
        }
        let job = self.f.translated(job)?;
        if job["requestState"].is_string() && job["requestState"] != "DONE" {
            // The reason can name a design, so only its kind is said.
            if fetch::translation_failure(&job).starts_with(LIMIT_REACHED) {
                let group = format!("{}{}", self.f.host(), fetch::endpoint_group(path));
                let mut seen = self.seen.borrow_mut();
                seen.held.insert(family(&group), None);
                return Err(format!("{LIMIT_REACHED}translation"));
            }
            return Ok(wrong("Onshape could not make the file"));
        }
        let compared = compare(
            &job,
            &[
                every("requestState", Text),
                every("resultExternalDataIds", List),
                every("resultExternalDataIds[]", Text),
            ],
        );
        if !compared.right() {
            return Ok(Came {
                compared,
                ..Came::default()
            });
        }
        let ids = values(&job, "resultExternalDataIds[]");
        let Some(id) = ids.first().and_then(|id| id.as_str()) else {
            return Ok(wrong("no file came"));
        };
        if single && ids.len() > 1 {
            return Ok(wrong("more than one file came"));
        }
        let path = format!("/documents/d/{}/externaldata/{id}", at.document);
        let (mut file, size) = self.download(&path)?;
        if size == 0 {
            return Ok(wrong("the file is empty"));
        }
        Ok(match right(file.file(), &mut self.examples) {
            Ok(note) => Came {
                note,
                ..Came::default()
            },
            Err(what) => wrong(what),
        })
    }

    /// The file is removed when it goes out of scope.
    fn download(&mut self, path: &str) -> Result<(PendingFile, u64), String> {
        let mut file = PendingFile::new(&self.scratch.0.join("file")).map_err(disk_error)?;
        self.f.download(path, file.file()).map_err(|e| {
            if e.starts_with("Could not save the download") {
                disk_error(e)
            } else {
                e
            }
        })?;
        let size = file.file().metadata().map_err(disk_error)?.len();
        Ok((file, size))
    }

    /// An uploaded file can be anything, also empty.
    fn uploaded(&mut self, path: &str) -> Result<Came, String> {
        self.download(path)?;
        Ok(Came::default())
    }

    /// Finds one example of each type, and checks the kinds of request it takes to do so. False:
    /// there is no use in going on.
    fn find(&mut self) -> Result<bool, String> {
        let signed_in = self.f.wait_for_sign_in(false).map(|()| {
            let session = self.seen.borrow().session.clone();
            let answer: Value = serde_json::from_str(&session).unwrap_or_default();
            let Ask::Json { fields, .. } = &SIGN_IN.ask else {
                return Came::default();
            };
            Came {
                compared: compare(&answer, fields),
                answer,
                ..Came::default()
            }
        });
        let refused = signed_in.is_err();
        let (line, _) = self.settle(SIGN_IN.name, signed_in)?;
        self.note(line);
        if refused {
            return Ok(false);
        }
        let documents = self.find_documents()?;
        self.find_tabs(&documents)?;
        self.find_parts(Of::PartStudio)?;
        Ok(true)
    }

    /// The first pages of the list, and one folder. The documents of the folder come first.
    fn find_documents(&mut self) -> Result<Vec<Link>, String> {
        let (mut documents, mut folder) = (Vec::new(), None);
        let mut company = Vec::new();
        let mut query = documents::first_page(None);
        for _ in 0..PAGES {
            let Some(asked) = query.take() else { break };
            let (mut line, answer) = self.ask(&DOCUMENT_LIST, &Place::default(), Some(&asked))?;
            let entries = documents_in(&answer);
            if line.outcome == Outcome::Right {
                line.add(compare(&json!({"items": entries}), LISTED_DOCUMENTS));
            }
            let read = documents::read_one(&self.f, &answer);
            if read.is_none() && line.outcome == Outcome::Right {
                line.different("the next page cannot be used");
            }
            let status = line.status;
            self.note(line);
            company.extend(entries.into_iter().filter(|e| e["owner"]["type"] == 1));
            if !company.is_empty() && !self.found.iter().any(|l| l.name == COMPANY.name) {
                let mut line = Line::new(COMPANY.name, Outcome::Right);
                line.status = status;
                if let Ask::Json { fields, .. } = &COMPANY.ask {
                    line.add(compare(&json!({ "items": company }), fields));
                }
                self.note(line);
            }
            let Some((links, folders, next)) = read else {
                break;
            };
            documents.extend(links);
            folder = folder.or(folders.into_iter().next());
            let enough = folder.is_some() && !company.is_empty() && documents.len() >= DOCUMENTS;
            query = next.filter(|_| !enough);
        }
        let Some(folder) = folder else {
            return Ok(documents);
        };
        let Some(query) = documents::first_page(Some(&folder)) else {
            // Its id is not one that can be put in an address.
            let mut line = Line::new(FOLDER.name, Outcome::Different);
            line.compared.other.push("items[].id".into());
            self.note(line);
            return Ok(documents);
        };
        let (mut line, answer) = self.ask(&FOLDER, &Place::default(), Some(&query))?;
        if line.outcome == Outcome::Right && documents::lists(&answer, &folder) {
            line.different("the account's own list came instead of the folder");
        } else if line.outcome == Outcome::Right {
            let entries = json!({"items": documents_in(&answer)});
            line.add(compare(&entries, LISTED_DOCUMENTS));
        }
        self.note(line);
        if let Some((mut inside, _, _)) = documents::read_one(&self.f, &answer) {
            inside.append(&mut documents);
            return Ok(inside);
        }
        Ok(documents)
    }

    fn find_tabs(&mut self, documents: &[Link]) -> Result<(), String> {
        let mut looked = Vec::new();
        let mut known = HashSet::new();
        for link in documents {
            if looked.len() == DOCUMENTS {
                break;
            }
            if !known.insert(&link.document_id) {
                continue;
            }
            let mut at = Place {
                document: link.document_id.clone(),
                workspace: link.workspace_or_version_id.clone(),
                ..Place::default()
            };
            let places = &mut self.examples.places;
            places.entry(Of::Document).or_insert_with(|| at.clone());
            looked.push(at.clone());
            let (line, answer) = self.ask(&REVISION, &at, None)?;
            self.note(line);
            // An answer that is not quite as expected is still used, so that one check says all.
            let Some(revision) = answer["microversion"].as_str() else {
                break;
            };
            at.revision = revision.to_owned();
            let (line, answer) = self.ask(&TABS, &at, None)?;
            self.note(line);
            if answer.is_null() {
                break;
            }
            self.take_tabs(&at, &answer, false);
            let types = [
                Of::PartStudio,
                Of::Assembly,
                Of::Drawing,
                Of::File,
                Of::FeatureStudio,
                Of::VariableStudio,
            ];
            let places = &self.examples.places;
            if types.iter().all(|of| places.contains_key(of)) {
                break;
            }
        }
        for at in looked.iter().take(VERSIONED) {
            let (line, answer) = self.ask(&VERSIONS, at, None)?;
            self.note(line);
            if answer.is_null() {
                break;
            }
            let versions = named_versions::chosen(&answer, NamedVersions::All);
            let Some(version) = versions.unwrap_or_default().into_iter().next() else {
                continue;
            };
            let mut at = Place {
                version: version.id,
                revision: version.microversion,
                ..at.clone()
            };
            self.examples.places.insert(Of::Version, at.clone());
            let (line, answer) = self.ask(&VERSION_REVISION, &at, None)?;
            self.note(line);
            if at.revision.is_empty() {
                at.revision = answer["microversion"].as_str().unwrap_or("").to_owned();
            }
            if at.revision.is_empty() {
                break;
            }
            let (line, answer) = self.ask(&VERSION_TABS, &at, None)?;
            self.note(line);
            self.take_tabs(&at, &answer, true);
            self.find_parts(Of::VersionPartStudio)?;
            break;
        }
        Ok(())
    }

    fn take_tabs(&mut self, at: &Place, tabs: &Value, version: bool) {
        for tab in tabs.as_array().into_iter().flatten() {
            let (Some(of), Some(id)) = (tab_type(tab, version), tab["id"].as_str()) else {
                continue;
            };
            let at = Place {
                tab: id.to_owned(),
                ..at.clone()
            };
            if matches!(of, Of::PartStudio | Of::VersionPartStudio) {
                self.studios.push((of, at.clone()));
            }
            self.examples.places.entry(of).or_insert(at);
        }
    }

    /// Takes the first Part Studio that has parts. None has: there is no example.
    fn find_parts(&mut self, of: Of) -> Result<(), String> {
        let studios = std::mem::take(&mut self.studios);
        let (mine, others): (Vec<_>, Vec<_>) =
            studios.into_iter().partition(|(kind, _)| *kind == of);
        self.studios = others;
        for (_, at) in mine.into_iter().take(STUDIOS) {
            let (line, answer) = self.ask(&PARTS, &at, None)?;
            self.note(line);
            if !answer.as_array().is_some_and(Vec::is_empty) {
                // Also when the parts are not listed as expected: the other kinds may work.
                self.examples.places.insert(of, at);
                return Ok(());
            }
        }
        self.examples.places.remove(&of);
        Ok(())
    }

    fn run(&mut self, host: &str, with_history: bool) -> Result<bool, String> {
        self.f.use_host(host)?;
        (self.say)("Reads the document list, and looks for one example of each kind.");
        let goes_on = self.find()?;
        let found = std::mem::take(&mut self.found);
        for row in FINDERS {
            match found.iter().find(|line| line.name == row.name) {
                Some(line) => self.finish(line),
                None => self.finish(&self.no_example(row.name)),
            }
        }
        if goes_on {
            for row in KINDS.iter().filter(|row| with_history || !row.slow) {
                let line = match self.examples.places.get(&row.of).cloned() {
                    Some(at) => self.ask(row, &at, None)?.0,
                    None => self.no_example(row.name),
                };
                self.finish(&line);
            }
        }
        if !with_history {
            (self.say)("The histories were not asked for. --with-history asks for them too: Onshape gives out only few of them a day.");
        }
        let end = match self.wrong {
            0 => "Everything that is there is as expected.".to_owned(),
            1 => "1 kind is not as expected.".to_owned(),
            n => format!("{n} kinds are not as expected."),
        };
        (self.say)(&end);
        Ok(self.wrong == 0)
    }
}

/// The entries of a page that are not folders and not in the trash.
fn documents_in(page: &Value) -> Vec<Value> {
    let entries = page["items"].as_array().into_iter().flatten();
    entries
        .filter(|entry| entry["isContainer"] != true && entry["trash"] != true)
        .cloned()
        .collect()
}

/// Keeps exports off the output folder while the check runs. Refuses while one uses it.
fn hold_folder(opts: &Options) -> Result<Option<std::fs::File>, String> {
    let Some(state) = opts.state_file.as_deref() else {
        return Ok(None);
    };
    resume::hold_for_reading(&Beside::Lock.path(&output_folder(state)?)).map_err(|()| {
        "An export is using this folder. Wait for it to finish, then try again.".to_owned()
    })
}

/// Asks the signed-in account once for each kind of request, and tells `say` one line about each.
/// True when everything that is there is as expected. Of `opts`, only the folders, the state file,
/// the pace, the address, and the browser settings count.
pub fn check_account(
    opts: &Options,
    with_history: bool,
    say: &dyn Fn(&str),
    cancel: Arc<AtomicBool>,
) -> Result<bool, String> {
    let mut opts = opts.clone();
    // It never waits for hours. A browser that is open belongs to an export, unless the caller says
    // with `keep_browser_open` that no export uses it.
    opts.wait_for_allowance = false;
    let _folder = hold_folder(&opts)?;
    let _profile = claim_profile(&opts)?;
    let mut session = open_window(&opts, &|_| {}, &cancel)?;
    check_account_with_transport(&opts, with_history, say, cancel, &mut session, &SystemClock)
}

/// [`check_account`] with an injectable browser request and time interface.
pub fn check_account_with_transport(
    opts: &Options,
    with_history: bool,
    say: &dyn Fn(&str),
    cancel: Arc<AtomicBool>,
    transport: &mut dyn Transport,
    clock: &dyn Clock,
) -> Result<bool, String> {
    let host = opts.host.as_deref().unwrap_or(documents::LIST_HOST);
    if valid_host(host).is_none() {
        return Err("The Onshape address must look like name.onshape.com.".into());
    }
    let _folder = hold_folder(opts)?;
    let out = output_folder(&opts.out_dir)?;
    std::fs::create_dir_all(&out).map_err(|_| "Could not open the chosen output folder.")?;
    disk::check(&out, &disk::available, &|_| {}, false)?;
    let scratch = Scratch::new(&out)?;
    let state = opts.state_file.as_deref().map(output_folder).transpose()?;
    let seen = RefCell::new(Seen {
        limits: limits::Limits::only_read(state.as_deref(), &opts.profile_dir),
        ..Seen::default()
    });
    let mut once = Once {
        inner: transport,
        seen: &seen,
        clock,
    };
    // The other events can hold an address, or say what is said here in another way.
    let events = |event: Event| match event {
        Event::SignInNeeded => say("Sign in to Onshape in the browser window."),
        Event::Paused { until } => say(&format!(
            "Few requests of this kind are left. Paused until {until}."
        )),
        _ => {}
    };
    let f = Fetcher::new(&mut once, clock, &events, cancel, opts.min_interval);
    let mut check = Check {
        f,
        seen: &seen,
        say,
        scratch: &scratch,
        examples: Examples::default(),
        studios: Vec::new(),
        found: Vec::new(),
        unclear: false,
        wrong: 0,
    };
    check.run(host, with_history)
}

/// The names of all kinds, for the tests.
#[cfg(test)]
pub(crate) fn names() -> Vec<&'static str> {
    let finders = FINDERS.iter().map(|row| row.name);
    finders.chain(KINDS.iter().map(|row| row.name)).collect()
}
