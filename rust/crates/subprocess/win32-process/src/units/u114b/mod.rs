#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{
    JobProcess, PipedProcess, ProcessHandle, SpawnedPipedProcess, close_handle_checked, drain_pipe,
    probe_job_support, spawn_current_token_job_process, spawn_inherited_job_process,
    spawn_piped_job_process, spawn_piped_process,
};

use std::fmt;

/// Win32 call failure with the exact API name and error code.
///
/// Mirrors the `Win32Error` diagnostic shape: the message reads
/// `{api} failed (Win32 {code})` with an optional `: {detail}` suffix.
#[derive(Debug)]
pub struct Win32Error {
    /// Win32 function whose checked result failed.
    pub api: &'static str,
    /// Exact GetLastError value or direct Win32 API error code.
    pub code: u32,
    /// Optional subject, such as the command or pipe position the call targeted.
    pub detail: Option<String>,
}

impl fmt::Display for Win32Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} failed (Win32 {})", self.api, self.code)?;
        if let Some(detail) = &self.detail {
            write!(formatter, ": {detail}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Win32Error {}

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

/// Sort and encode one Windows environment block from UTF-16 key/value unit
/// pairs, mirroring `encodeWindowsEnvironment`: entries are stable-sorted by
/// their uppercase-folded key, keys colliding only by case are both retained
/// in input order, and the block ends with a double NUL terminator.
pub fn encode_environment_block(mut entries: Vec<(Vec<u16>, Vec<u16>)>) -> Vec<u16> {
    entries.sort_by(|left, right| fold_key(&left.0).cmp(&fold_key(&right.0)));
    let mut output = Vec::new();
    for (key, value) in entries {
        output.extend(key);
        output.push(b'=' as u16);
        output.extend(value);
        output.push(0);
    }
    if output.is_empty() {
        output.push(0);
    }
    output.push(0);
    output
}

fn fold_key(units: &[u16]) -> String {
    String::from_utf16_lossy(units).to_uppercase()
}

/// CRT descriptor flag marking an open entry.
pub const CRT_FOPEN: u8 = 0x01;
/// CRT descriptor flag marking a pipe entry.
pub const CRT_FPIPE: u8 = 0x08;
/// CRT descriptor flag marking a character-device entry.
pub const CRT_FDEV: u8 = 0x40;
/// Empty CRT descriptor table handle slot.
pub const CRT_INVALID_HANDLE: u64 = 0xffff_ffff_ffff_ffff;

/// Encode the CRT startup descriptor table carried in STARTUPINFO's reserved
/// fields before the child runtime allocates descriptors.
///
/// Mirrors `inheritedControlStdio`: the layout is a little-endian u32 descriptor
/// count, one flag byte per descriptor, then one 64-bit handle per descriptor.
/// Empty slots stay closed with the invalid-handle pattern. `slots` is a list
/// of `(file descriptor, handle value, flag bits)` entries.
pub fn encode_crt_descriptor_table(count: u32, slots: &[(u32, u64, u8)]) -> Vec<u8> {
    let count = count as usize;
    let handle_offset = 4 + count;
    let mut bytes = vec![0u8; handle_offset + count * 8];
    bytes[0..4].copy_from_slice(&(count as u32).to_le_bytes());
    for index in 0..count {
        bytes[handle_offset + index * 8..handle_offset + index * 8 + 8]
            .copy_from_slice(&CRT_INVALID_HANDLE.to_le_bytes());
    }
    for &(fd, handle, flags) in slots {
        bytes[4 + fd as usize] = flags;
        let at = handle_offset + fd as usize * 8;
        bytes[at..at + 8].copy_from_slice(&handle.to_le_bytes());
    }
    bytes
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

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn decode(block: &[u16]) -> Vec<String> {
        block
            .split(|unit| *unit == 0)
            .take_while(|part| !part.is_empty())
            .map(|part| String::from_utf16(part).unwrap())
            .collect()
    }

    #[test]
    fn quotes_for_the_windows_argv_parser() {
        // Oracle cases from the source quote spec, verbatim.
        let cases: [(&str, &str); 8] = [
            ("", r#""""#),
            ("a", "a"),
            ("a b", r#""a b""#),
            (r#"a"b"#, r#""a\"b""#),
            (r"a\b", r"a\b"),
            ("a b\\", r#""a b\\""#),
            ("a b\\\\", r#""a b\\\\""#),
            ("a\\\\\"b", r#""a\\\\\"b""#),
        ];
        for (input, expected) in cases {
            assert_eq!(quote_arg(input), expected, "quoting {input:?}");
        }
        assert_eq!(
            build_command_line("C:\\Program Files\\tool.exe", &["a b", "c"]),
            r#""C:\Program Files\tool.exe" "a b" c"#
        );
    }

    #[test]
    fn environment_block_stable_sorts_by_folded_key_and_keeps_case_collisions() {
        let block = encode_environment_block(vec![
            (units("beta"), units("2")),
            (units("ALPHA"), units("1")),
            (units("Path"), units("x")),
            (units("PATH"), units("y")),
        ]);
        // The folded sort orders ALPHA < BETA < PATH; the colliding Path/PATH
        // pair keeps input order, matching the TypeScript stable sort.
        assert_eq!(
            decode(&block),
            vec!["ALPHA=1", "beta=2", "Path=x", "PATH=y"]
        );
        assert_eq!(block[block.len() - 1], 0);
    }

    #[test]
    fn environment_block_matches_the_source_spawn_vector() {
        // Exact ordering asserted by the source ordinary-process spec, including
        // the =C: drive key and case-colliding alpha/ALPHA insertion order.
        let block = encode_environment_block(vec![
            (units("ZED"), units("last")),
            (units("=C:"), units("C:\\work")),
            (units("alpha"), units("first")),
            (units("ALPHA"), units("same-folded-key")),
            (units("_A"), units("underscore")),
        ]);
        assert_eq!(
            decode(&block),
            vec![
                "=C:=C:\\work",
                "alpha=first",
                "ALPHA=same-folded-key",
                "ZED=last",
                "_A=underscore",
            ]
        );
        assert!(
            block.ends_with(&[0, 0]),
            "block ends with a double terminator"
        );
        // utf16le byte length of the exact source oracle string.
        assert_eq!(
            block.len(),
            "=C:=C:\\work\0alpha=first\0ALPHA=same-folded-key\0ZED=last\0_A=underscore\0\0".len()
        );
    }

    #[test]
    fn crt_descriptor_table_matches_the_source_byte_layout() {
        // fd 7 control pipe beside stdin/stdout/stderr: count 8, handles at offset 12.
        let table = encode_crt_descriptor_table(
            8,
            &[
                (0, 0x11, CRT_FOPEN | CRT_FDEV),
                (1, 0x22, CRT_FOPEN | CRT_FPIPE),
                (2, 0x33, CRT_FOPEN | CRT_FPIPE),
                (7, 0x44, CRT_FOPEN | CRT_FPIPE),
            ],
        );
        assert_eq!(table.len(), 4 + 8 + 8 * 8);
        assert_eq!(u32::from_le_bytes(table[0..4].try_into().unwrap()), 8);
        assert_eq!(table[4], CRT_FOPEN | CRT_FDEV);
        assert_eq!(table[4 + 7], CRT_FOPEN | CRT_FPIPE);
        assert_eq!(table[4 + 3], 0, "unassigned descriptor slots stay closed");
        assert_eq!(
            u64::from_le_bytes(table[12..20].try_into().unwrap()),
            0x11,
            "fd 0 handle leads the handle array"
        );
        assert_eq!(
            u64::from_le_bytes(table[12 + 7 * 8..12 + 7 * 8 + 8].try_into().unwrap()),
            0x44
        );
        assert_eq!(
            u64::from_le_bytes(table[12 + 3 * 8..12 + 3 * 8 + 8].try_into().unwrap()),
            CRT_INVALID_HANDLE,
            "empty slots keep the invalid-handle pattern"
        );
    }

    #[test]
    fn win32_error_formats_the_api_code_and_detail() {
        assert_eq!(
            Win32Error {
                api: "CreateProcessW",
                code: 2,
                detail: None,
            }
            .to_string(),
            "CreateProcessW failed (Win32 2)"
        );
        assert_eq!(
            Win32Error {
                api: "CloseHandle",
                code: 6,
                detail: Some("job cleanup".to_string()),
            }
            .to_string(),
            "CloseHandle failed (Win32 6): job cleanup"
        );
    }
}
