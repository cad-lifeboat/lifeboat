//! The kinds of files beyond the shapes, drawings, uploaded files, and histories. How strictly
//! Onshape limits their requests shows only in a real export. One rule for all of them: a request
//! limit on one kind ends only that kind for the rest of the export, and says so. The export goes
//! on. With waiting on, the export waits first, as for everything else.
use super::*;

macro_rules! kinds {
    ($($kind:ident => $message:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Kind {
            $($kind,)+
        }

        impl Kind {
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[$(Self::$kind,)+];

            /// What is said when a limit ends this kind.
            pub(crate) const fn message(self) -> &'static str {
                match self {
                    $(Self::$kind => $message,)+
                }
            }
        }
    };
}

// In the order in which an export asks for them.
kinds! {
    FeatureStudios => "Onshape's request limit for Feature Studios is reached. A later run tries again.",
    VariableStudios => "Onshape's request limit for Variable Studios is reached. A later run tries again.",
    DrawingFormats => "Onshape's request limit is reached, so the remaining DWG and DXF files are left for a later run. The PDFs are saved.",
    ShapeFormats => "Onshape's request limit is reached, so the remaining Parasolid files are left for a later run. The STEP files are saved.",
    Definitions => "Onshape's request limit is reached, so the remaining lists of parts and mates are left for a later run. The STEP files are saved.",
    Parts => "Onshape's request limit is reached, so the remaining part properties and parts lists are left for a later run. Your designs are saved.",
    Configurations => "Onshape's request limit is reached, so the remaining configurations are left for a later run. Your designs are saved.",
    Versions => "Onshape's request limit is reached, so the remaining named versions are left for a later run. The current state is saved.",
}

/// The message to end `kind` with, when this error is a request limit.
pub(crate) fn limit(kind: Kind, error: &str) -> Option<&'static str> {
    error
        .starts_with(fetch::LIMIT_REACHED)
        .then(|| kind.message())
}
