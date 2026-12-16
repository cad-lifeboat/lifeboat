use icu_normalizer::DecomposingNormalizer;

/// A key that is equal for names a disk may treat as the same file: names that differ only in
/// letter case (Windows, macOS) or in how accents are stored (macOS). Upper case also joins
/// pairs lower case keeps apart, such as "ß" and "SS". For comparing only, never for saving.
pub(super) fn key(text: &str) -> String {
    let nfd = DecomposingNormalizer::new_nfd();
    let upper = nfd.normalize(text).to_uppercase();
    nfd.normalize(&upper).into_owned()
}
