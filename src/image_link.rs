//! Only NoteXX-generated PNG names are resolved inside the local Images directory.
pub fn parse(uri: &str) -> Option<(&str, Option<u32>)> {
    let name = uri.strip_prefix("notexx-image:")?;
    let (name, width) = match name.split_once("#width=") {
        Some((name, n)) => (name, Some(n.parse::<u32>().ok()?.clamp(1, 16384))),
        None => (name, None),
    };
    let id = name.strip_suffix(".png")?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((name, width))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn only_local_png_ids_and_numeric_widths_are_accepted() {
        let name = "0123456789abcdef0123456789abcdef.png";
        assert_eq!(
            parse(&format!("notexx-image:{name}#width=120")),
            Some((name, Some(120)))
        );
        for bad in [
            format!("notexx-image:../{name}"),
            format!("notexx-image:{name}#width=-1"),
            format!("https://{name}"),
        ] {
            assert!(parse(&bad).is_none());
        }
    }
}
