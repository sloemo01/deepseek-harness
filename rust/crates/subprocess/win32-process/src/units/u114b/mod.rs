#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{JobProcess, spawn_piped_process};

pub fn quote_arg(argument: &str) -> String {
    let mut output = Vec::new();
    quote_wide(&argument.encode_utf16().collect::<Vec<_>>(), &mut output);
    String::from_utf16(&output).expect("quoting preserves valid UTF-16")
}

pub fn build_command_line(program: &str, args: &[&str]) -> String {
    std::iter::once(program)
        .chain(args.iter().copied())
        .map(quote_arg)
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote_wide(arg: &[u16], output: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let needs_quotes = |unit| matches!(unit, QUOTE | 0x0009..=0x000D | 0x0020 | 0x00A0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF);
    if !arg.is_empty() && !arg.iter().copied().any(needs_quotes) {
        output.extend_from_slice(arg);
        return;
    }
    output.push(QUOTE);
    let mut slashes = 0;
    for &unit in arg {
        if unit == SLASH {
            slashes += 1;
            continue;
        }
        output.extend(std::iter::repeat_n(
            SLASH,
            if unit == QUOTE {
                slashes * 2 + 1
            } else {
                slashes
            },
        ));
        output.push(unit);
        slashes = 0;
    }
    output.extend(std::iter::repeat_n(SLASH, slashes * 2));
    output.push(QUOTE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_for_the_windows_argv_parser() {
        assert_eq!(quote_arg(""), r#""""#);
        assert_eq!(quote_arg(r"plain\"), r"plain\");
        assert_eq!(quote_arg("space and café"), "\"space and café\"");
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(quote_arg(r"space \"), r#""space \\""#);
        assert_eq!(
            build_command_line(r"C:\Program Files\app.exe", &["", "x"]),
            r#""C:\Program Files\app.exe" "" x"#
        );
    }
}
