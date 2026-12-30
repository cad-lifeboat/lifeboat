use super::*;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";
const ASM: &str = "abcdef0123456789abcdef01";

/// An assembly with nothing in it: one product and its origin.
const EMPTY: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('Assembly 1','2026-01-01T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));
ENDSEC;
DATA;
#1=APPLICATION_CONTEXT('managed model based 3d engineering');
#2=APPLICATION_PROTOCOL_DEFINITION('international standard','ap242',2014,#1);
#3=PRODUCT_CONTEXT('',#1,'mechanical');
#4=PRODUCT('Assembly 1','it''s (empty); #99','',(#3));
#5=PRODUCT_DEFINITION_FORMATION('','',#4);
#6=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#7=PRODUCT_DEFINITION('design','',#5,#6);
#8=PRODUCT_DEFINITION_SHAPE('','',#7);
#9=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.));
#10=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#11=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#12=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#9,'distance_accuracy_value','');
#13=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#12))
GLOBAL_UNIT_ASSIGNED_CONTEXT((#9,#10,#11))REPRESENTATION_CONTEXT('',''));
/* the origin */
#14=CARTESIAN_POINT('',(0.,0.,0.));
#15=DIRECTION('',(0.,0.,1.));
#16=DIRECTION('',(1.,0.,0.));
#17=AXIS2_PLACEMENT_3D('',#14,#15,#16);
#18=SHAPE_REPRESENTATION('',(#17),#13);
#19=SHAPE_DEFINITION_REPRESENTATION(#8,#18);
#20=PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#4));
ENDSEC;
END-ISO-10303-21;
";

/// As Onshape wrote it in a real export (2026-12-22), without its texts: the origin is also shown
/// as a mapped item of the assembly itself.
const REAL: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
ENDSEC;
DATA;
#3=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#4=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925),#3);
#5=(CONVERSION_BASED_UNIT('',#4)NAMED_UNIT(#6)PLANE_ANGLE_UNIT());
#6=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);
#7=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#8=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#9=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.000000E-03),#8,'','');
#10=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#9))
GLOBAL_UNIT_ASSIGNED_CONTEXT((#8,#5,#7))REPRESENTATION_CONTEXT('',''));
#12=CARTESIAN_POINT('',(0.,0.,0.));
#13=DIRECTION('',(0.,0.,1.));
#14=DIRECTION('',(1.,0.,0.));
#15=AXIS2_PLACEMENT_3D('',#12,#13,#14);
#16=SHAPE_REPRESENTATION('',(#15),#10);
#27=MAPPED_ITEM('',#26,#15);
#26=REPRESENTATION_MAP(#15,#16);
#28=APPLICATION_CONTEXT('');
#29=APPLICATION_PROTOCOL_DEFINITION('','',2022,#28);
#30=PRODUCT_CONTEXT('',#28,'');
#31=PRODUCT_DEFINITION_CONTEXT('',#28,'');
#24=PRODUCT('','','',(#30));
#32=PRODUCT_RELATED_PRODUCT_CATEGORY('','',(#24));
#33=PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE('','',#24,.NOT_KNOWN.);
#25=PRODUCT_DEFINITION('','',#33,#31);
#23=PRODUCT_DEFINITION_SHAPE('','',#25);
#34=SHAPE_DEFINITION_REPRESENTATION(#23,#16);
#11=DRAUGHTING_MODEL('',(#27),#10);
ENDSEC;
END-ISO-10303-21;
";

/// The empty file with more entries in its data section.
fn with(entries: &str) -> String {
    EMPTY.replace("ENDSEC;\nEND-ISO", &format!("{entries}\nENDSEC;\nEND-ISO"))
}

#[test]
fn only_a_whole_file_without_shape_is_empty() {
    assert!(assembly::is_empty_step(EMPTY.as_bytes()));
    assert!(assembly::is_empty_step(REAL.as_bytes()));
    assert!(assembly::is_empty_step(
        EMPTY.replace('\n', "\r\n").as_bytes()
    ));
    let one_part = with("#30=MANIFOLD_SOLID_BREP('Part 1',#31);");
    let sub_assemblies = with(
        "#30=PRODUCT('Sub','','',(#3));\n#31=NEXT_ASSEMBLY_USAGE_OCCURRENCE('1','','',#7,#7,$);",
    );
    let placed = with("#30=ITEM_DEFINED_TRANSFORMATION('','',#17,#17);");
    let surfaces = with("#30=SHELL_BASED_SURFACE_MODEL('',(#31));");
    let wires = with("#30=GEOMETRIC_CURVE_SET('',(#31));");
    let unknown = with("#30=SOMETHING_NEW('');");
    let part_of_several = with("#30=(PRODUCT_CONTEXT()SOMETHING_NEW());");
    let lone_point = EMPTY.replace("(#17),#13", "(#17,#14),#13");
    let second_product = with("#30=PRODUCT('Other','','',(#3));");
    for kept in [
        one_part,
        sub_assemblies,
        placed,
        surfaces,
        wires,
        unknown,
        part_of_several,
        lone_point,
        second_product,
    ] {
        assert!(!assembly::is_empty_step(kept.as_bytes()), "{kept}");
    }
    for damaged in [
        "",
        "assembly placed parts",
        "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
        &EMPTY[..EMPTY.len() - 20],
        &EMPTY.replace("#1=APPLICATION_CONTEXT('", "#1=APPLICATION_CONTEXT("),
        &EMPTY.replace("#18=SHAPE_REPRESENTATION('',(#17),#13);", "#18=;"),
        &EMPTY.replace("(#8,#18);", "(#8,#18;"),
        &EMPTY.replace("/* the origin */", "/* the origin"),
        &format!("{EMPTY}more"),
    ] {
        assert!(!assembly::is_empty_step(damaged.as_bytes()), "{damaged}");
    }
}

struct Server {
    step: String,
    revision: &'static str,
    calls: Vec<String>,
}
impl Transport for Server {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.calls.push(path.to_owned());
        let text = if path.ends_with("/elements") {
            json!([{"id":ASM,"name":"Assembly 1","elementType":"ASSEMBLY"}]).to_string()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":self.revision}).to_string()
        } else if path.starts_with("/assemblies/") {
            json!({"requestState":"DONE","resultExternalDataIds":["assembly"]}).to_string()
        } else if path.ends_with("/externaldata/assembly") {
            self.step.clone()
        } else {
            "{}".into()
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}
impl Server {
    fn new(step: &str) -> Self {
        Self {
            step: step.to_owned(),
            revision: "mid",
            calls: Vec::new(),
        }
    }
    /// How often the assembly was asked to be translated or downloaded since the last look.
    fn asked(&mut self) -> usize {
        std::mem::take(&mut self.calls)
            .iter()
            .filter(|path| path.starts_with("/assemblies/") || path.contains("/externaldata/"))
            .count()
    }
}

struct Still;
impl Clock for Still {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH
    }
    fn sleep(&self, _: Duration) {}
}

fn run(opts: &Options, server: &mut Server) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_with_transport(
        &[format!(
            "https://cad.onshape.com/documents/{ID}/w/{ID}/e/{ASM}"
        )],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        server,
        &Still,
    )
    .unwrap();
    (summary, events.into_inner())
}

fn options() -> (PathBuf, Options) {
    let dir = super::tests::dir();
    let mut opts = Options::new(dir.join("profile"), dir.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state"));
    (dir, opts)
}

fn step_files(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".step"))
        .count()
}

#[test]
fn an_empty_assembly_is_done_without_a_file_and_not_asked_for_again() {
    let (dir, opts) = options();
    let mut server = Server::new(EMPTY);
    let (summary, events) = run(&opts, &mut server);
    assert_eq!((summary.saved, summary.failed, summary.skipped), (0, 0, 0));
    assert_eq!(summary.empty_tabs, 1);
    assert_eq!(server.asked(), 2);
    assert_eq!(step_files(&dir), 0);
    assert!(events.iter().any(|e| matches!(e, Event::Step { text }
        if text == "Assembly 1: empty assembly, so there is no STEP file for it.")));
    assert!(!events.iter().any(|e| matches!(
        e,
        Event::Error { .. } | Event::Saved { .. } | Event::FailedItem { .. }
    )));
    let page = events.iter().rev().find_map(|e| match e {
        Event::Overview(page) => Some((page.saved, page.failed)),
        _ => None,
    });
    assert_eq!(page, Some((1, 0)));

    let (summary, _) = run(&opts, &mut server);
    assert_eq!((summary.saved, summary.failed, summary.skipped), (0, 0, 0));
    assert_eq!(summary.empty_tabs, 1);
    assert_eq!(server.asked(), 0);

    // An edited tab is asked for again, and saved when it holds something now.
    server.revision = "later";
    server.step = with("#30=MANIFOLD_SOLID_BREP('Part 1',#31);");
    assert_eq!(run(&opts, &mut server).0.saved, 1);
    assert_eq!(server.asked(), 2);
    assert_eq!(step_files(&dir), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_saved_by_an_older_version_stays() {
    let (dir, opts) = options();
    let path = dir.join("old.step");
    std::fs::write(&path, EMPTY).unwrap();
    std::fs::write(
        dir.join("state"),
        json!([{"document":ID,"element":ASM,"microversion":"mid","path":path,
            "file_size":EMPTY.len()}])
        .to_string(),
    )
    .unwrap();
    let mut server = Server::new(EMPTY);
    let (summary, _) = run(&opts, &mut server);
    assert_eq!((summary.saved, summary.skipped), (0, 1));
    assert_eq!(server.asked(), 0);
    assert_eq!(std::fs::read(&path).unwrap(), EMPTY.as_bytes());
    assert!(!dir.join("state.empty").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A document with one Part Studio.
struct Studio {
    features: Value,
    /// None: Onshape will not list the parts.
    parts: Option<Value>,
    step: String,
    translations: usize,
    /// The steps before the end mark.
    bar: Option<usize>,
}
impl Transport for Studio {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let mut status = 200;
        let text = if path.ends_with("/elements") {
            json!([{"id":ASM,"name":"Part Studio 1","elementType":"PARTSTUDIO"}]).to_string()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("/features") {
            json!({"features":self.features,"rollbackIndex":self.bar}).to_string()
        } else if path.starts_with("/parts/") {
            match &self.parts {
                Some(parts) => parts.to_string(),
                None => {
                    status = 404;
                    String::new()
                }
            }
        } else if path.ends_with("/export/step") {
            self.translations += 1;
            json!({"requestState":"DONE","resultExternalDataIds":["shape"]}).to_string()
        } else if path.ends_with("/externaldata/shape") {
            self.step.clone()
        } else {
            "{}".into()
        };
        Ok(Response {
            status,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}

fn run_studio(opts: &Options, server: &mut Studio) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_with_transport(
        &[format!("https://cad.onshape.com/documents/{ID}/w/{ID}")],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        server,
        &Still,
    )
    .unwrap();
    (summary, events.into_inner())
}

#[test]
fn an_empty_part_studio_keeps_its_history_and_is_named() {
    let (dir, opts) = options();
    let mut server = Studio {
        features: json!([]),
        parts: Some(json!([])),
        step: EMPTY.into(),
        translations: 0,
        bar: None,
    };
    let (summary, events) = run_studio(&opts, &mut server);
    assert_eq!(
        (summary.saved, summary.failed, summary.empty_tabs),
        (0, 0, 1)
    );
    assert_eq!(server.translations, 0);
    assert_eq!(step_files(&dir), 0);
    assert!(events.iter().any(|e| matches!(e, Event::Step { text }
        if text == "Part Studio 1: empty Part Studio, so there is no STEP file for it.")));
    assert!(!events.iter().any(|e| matches!(e, Event::NoStep { .. })));
    assert_eq!(resume::load(opts.state_file.as_deref()).unwrap().len(), 1);

    let (summary, _) = run_studio(&opts, &mut server);
    assert_eq!((summary.skipped, summary.empty_tabs), (1, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_without_shape_is_left_out_only_when_no_part_is_listed() {
    let curve = with("#30=GEOMETRIC_CURVE_SET('',(#31));");
    for (parts, step, kept) in [
        (None, EMPTY.to_owned(), false),
        (None, curve, true),
        (Some(json!([{"partId":"p"}])), EMPTY.to_owned(), true),
    ] {
        let (dir, opts) = options();
        let mut server = Studio {
            features: json!([{"featureType":"helix","featureId":"h"}]),
            parts,
            step,
            translations: 0,
            bar: None,
        };
        let (summary, _) = run_studio(&opts, &mut server);
        assert_eq!(server.translations, 1);
        assert_eq!(
            (summary.saved, summary.empty_tabs, summary.failed),
            (usize::from(kept), usize::from(!kept), 0)
        );
        assert_eq!(step_files(&dir), usize::from(kept));
        std::fs::remove_dir_all(dir).unwrap();
    }
    // A broken file is not an empty one: the check at the end saves that tab once more.
    let (dir, opts) = options();
    let mut server = Studio {
        features: json!([{"featureType":"helix","featureId":"h"}]),
        parts: None,
        step: "not a STEP file".to_owned(),
        translations: 0,
        bar: None,
    };
    let (summary, _) = run_studio(&opts, &mut server);
    assert_eq!(server.translations, 2);
    assert_eq!(summary.empty_tabs, 0);
    assert!(step_files(&dir) > 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_part_studio_without_a_part_before_its_end_mark_is_not_called_empty() {
    for parts in [None, Some(json!([]))] {
        let (dir, opts) = options();
        let mut server = Studio {
            features: json!([{"featureType":"helix","featureId":"h"}]),
            parts,
            step: EMPTY.into(),
            translations: 0,
            bar: Some(0),
        };
        let (summary, events) = run_studio(&opts, &mut server);
        assert_eq!(
            (summary.saved, summary.empty_tabs, summary.failed),
            (1, 0, 0)
        );
        assert_eq!(step_files(&dir), 0);
        assert!(events.iter().any(|e| matches!(e, Event::Step { text }
            if text == "Part Studio 1 has no part before its end mark, so there is no STEP file for it.")));
        assert!(events.iter().any(|e| matches!(e, Event::NoStep { .. })));
        assert!(events.iter().any(|e| matches!(
            e,
            Event::EndMark {
                step: 0,
                steps: 1,
                ..
            }
        )));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
