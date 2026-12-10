/// Join English list items with a serial comma. Use "and" or "or".
pub fn join_list(items: &[&str], conjunction: &str) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).into(),
        [one, two] => format!("{one} {conjunction} {two}"),
        [first @ .., last] => format!("{}, {conjunction} {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::join_list;

    #[test]
    fn english_lists() {
        assert_eq!(join_list(&[], "and"), "");
        assert_eq!(join_list(&["a"], "and"), "a");
        assert_eq!(join_list(&["a", "b"], "and"), "a and b");
        assert_eq!(join_list(&["a", "b", "c"], "and"), "a, b, and c");
        assert_eq!(join_list(&["a", "b", "c", "d"], "or"), "a, b, c, or d");
    }
}
