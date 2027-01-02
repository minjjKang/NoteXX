//! Shared F5 format. The caller supplies local Gregorian time in year-to-second order.
use std::fmt::Write;

pub fn render(
    pattern: &str,
    [year, month, day, hour, minute, second]: [u16; 6],
) -> Result<String, &'static str> {
    if pattern.len() > 96 || pattern.chars().any(char::is_control) {
        return Err("줄 바꿈 없이 96바이트 이내로 입력하세요.");
    }
    let tokens = [
        ("YYYY", year),
        ("YY", year % 100),
        ("MM", month),
        ("DD", day),
        ("HH", hour),
        ("mm", minute),
        ("ss", second),
    ];
    let mut rest = pattern;
    let mut output = String::new();
    let mut found = false;
    while let Some(c) = rest.chars().next() {
        if let Some(&(token, value)) = tokens.iter().find(|(token, _)| rest.starts_with(token)) {
            write!(output, "{value:0width$}", width = token.len()).unwrap();
            rest = &rest[token.len()..];
            found = true;
        } else if c.is_ascii_alphabetic() {
            return Err("YYYY, YY, MM, DD, HH, mm, ss의 대소문자를 확인하세요.");
        } else {
            output.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !found {
        return Err("날짜나 시간 기호를 넣거나 비워 두세요.");
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_patterns_distinguish_months_from_minutes() {
        let now = [2027, 1, 2, 8, 5, 9];
        assert_eq!(render("YYYYMMDD", now).unwrap(), "20270102");
        assert_eq!(
            render("YY년 MM월 DD일 HH:mm:ss", now).unwrap(),
            "27년 01월 02일 08:05:09"
        );
        assert_eq!(render("HH:mm", now).unwrap(), "08:05");
        for invalid in ["YYYY-M-D", "yyyy", "---", "YYYY\nDD", &"MM".repeat(49)] {
            assert!(render(invalid, now).is_err());
        }
    }
}
