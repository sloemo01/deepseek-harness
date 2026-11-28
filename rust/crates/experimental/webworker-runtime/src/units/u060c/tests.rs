//! Behavior tests for the shell port, run over the in-memory VFS adapter.

use std::collections::HashMap;
use std::rc::Rc;

use crate::units::u052b::memory_vfs::MemoryVfs;

use super::host_fs::MemoryShellFs;
use super::interpret::{ShellRunOptions, run_shell_command};
use super::programs_files::file_programs;
use super::programs_text::text_programs;
use super::shell_types::{ShellFileSystem, ShellProgram};

fn table() -> HashMap<String, ShellProgram> {
    let mut table = file_programs();
    table.extend(text_programs());
    // Test-only stand-ins for the builtins another unit owns; the interpreter
    // structure (`&&`/`||`/status) is what these tests exercise.
    fn yes(
        _argv: &[String],
        _io: &super::shell_types::ShellIo,
        _state: &mut super::shell_types::ShellState,
        _fs: &Rc<dyn ShellFileSystem>,
    ) -> Result<i32, super::shell_types::ProgramDefect> {
        Ok(0)
    }
    fn no(
        _argv: &[String],
        _io: &super::shell_types::ShellIo,
        _state: &mut super::shell_types::ShellState,
        _fs: &Rc<dyn ShellFileSystem>,
    ) -> Result<i32, super::shell_types::ProgramDefect> {
        Ok(1)
    }
    table.insert("true".to_string(), Rc::new(yes));
    table.insert("false".to_string(), Rc::new(no));
    table
}

fn fs_with(files: &[(&str, &str)]) -> Rc<dyn ShellFileSystem> {
    let mut vfs = MemoryVfs::new();
    for (path, text) in files {
        vfs.seed(path, text.as_bytes().to_vec());
    }
    MemoryShellFs::new(vfs)
}

fn run(source: &str, files: &[(&str, &str)]) -> (i32, String, String) {
    let fs = fs_with(files);
    let options = ShellRunOptions::new("/", fs);
    let outcome = run_shell_command(source, &options, &table());
    (outcome.exit_code, outcome.stdout, outcome.stderr)
}

#[test]
fn echo_writes_a_line() {
    let (status, stdout, stderr) = run("echo hello world", &[]);
    assert_eq!(
        (status, stdout.as_str(), stderr.as_str()),
        (0, "hello world\n", "")
    );
}

#[test]
fn echo_suppresses_the_newline_with_dash_n() {
    let (_, stdout, _) = run("echo -n hi", &[]);
    assert_eq!(stdout, "hi");
}

#[test]
fn unknown_command_reports_127() {
    let (status, _, stderr) = run("frobnicate", &[]);
    assert_eq!(status, 127);
    assert_eq!(stderr, "bash: frobnicate: command not found\n");
}

#[test]
fn syntax_error_reports_2() {
    let (status, _, stderr) = run("echo $(", &[]);
    assert_eq!(status, 2);
    assert!(stderr.starts_with("bash: syntax error: "), "{stderr}");
}

#[test]
fn pipelines_hand_stdout_along() {
    let (_, stdout, _) = run("printf 'a\\nb\\na\\n' | sort | uniq -c", &[]);
    assert_eq!(stdout, "      2 a\n      1 b\n");
}

#[test]
fn pipe_merges_stderr_with_pipe_ampersand() {
    let (_, stdout, _) = run("ls /missing |& cat", &[]);
    assert!(stdout.contains("No such file or directory"), "{stdout}");
}

#[test]
fn pipe_without_ampersand_keeps_stderr() {
    let (_, stdout, stderr) = run("ls /missing | cat", &[]);
    assert_eq!(stdout, "");
    assert!(stderr.contains("No such file or directory"));
}

#[test]
fn and_or_chains_evaluate_left_to_right() {
    let (_, stdout, _) = run("false && echo skipped || echo ran", &[]);
    assert_eq!(stdout, "ran\n");
    let (_, stdout, _) = run("true && echo yes", &[]);
    assert_eq!(stdout, "yes\n");
    let (status, _, _) = run("true && false", &[]);
    assert_eq!(status, 1);
}

#[test]
fn variables_expand_and_assign() {
    let (_, stdout, _) = run("x=hello; echo $x", &[]);
    assert_eq!(stdout, "hello\n");
}

#[test]
fn default_and_alternative_values() {
    let (_, stdout, _) = run("echo ${unset:-fallback} ${unset2:+alt}", &[]);
    assert_eq!(stdout, "fallback \n");
}

#[test]
fn unquoted_variables_split_on_whitespace() {
    let (_, stdout, _) = run("x='a b'; echo $x", &[]);
    assert_eq!(stdout, "a b\n");
}

#[test]
fn command_substitution_captures_stdout() {
    let (_, stdout, _) = run("echo pre$(echo nested)post", &[]);
    assert_eq!(stdout, "prenestedpost\n");
}

#[test]
fn arithmetic_evaluates() {
    let (_, stdout, _) = run("echo $((2 + 3 * 4))", &[]);
    assert_eq!(stdout, "14\n");
}

#[test]
fn last_status_expands() {
    let (_, stdout, _) = run("false; echo $?", &[]);
    assert_eq!(stdout, "1\n");
}

#[test]
fn redirect_writes_a_file() {
    let fs = fs_with(&[]);
    let options = ShellRunOptions::new("/", fs.clone());
    let outcome = run_shell_command("echo content > /out.txt", &options, &table());
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(fs.read_text("/out.txt").unwrap(), "content\n");
}

#[test]
fn redirect_appends() {
    let fs = fs_with(&[("/out.txt", "first\n")]);
    let options = ShellRunOptions::new("/", fs.clone());
    run_shell_command("echo second >> /out.txt", &options, &table());
    assert_eq!(fs.read_text("/out.txt").unwrap(), "first\nsecond\n");
}

#[test]
fn truncate_happens_even_without_writes() {
    let fs = fs_with(&[("/out.txt", "old")]);
    let options = ShellRunOptions::new("/", fs.clone());
    run_shell_command("true > /out.txt", &options, &table());
    assert_eq!(fs.read_text("/out.txt").unwrap(), "");
}

#[test]
fn input_redirect_feeds_stdin() {
    let (_, stdout, _) = run("cat < /in.txt", &[("/in.txt", "fed\n")]);
    assert_eq!(stdout, "fed\n");
}

#[test]
fn here_string_feeds_stdin() {
    let (_, stdout, _) = run("cat <<< here", &[]);
    assert_eq!(stdout, "here\n");
}

#[test]
fn stderr_merges_into_stdout_with_dup() {
    let (_, stdout, _) = run("ls /missing 2>&1", &[]);
    assert!(stdout.contains("No such file or directory"), "{stdout}");
}

#[test]
fn glob_expands_against_the_vfs() {
    let (_, stdout, _) = run("ls *.txt", &[("/a.txt", ""), ("/b.txt", ""), ("/c.rs", "")]);
    assert_eq!(stdout, "a.txt\nb.txt\n");
}

#[test]
fn unmatched_glob_passes_through() {
    let (_, stdout, _) = run("echo *.none", &[]);
    assert_eq!(stdout, "*.none\n");
}

#[test]
fn subshell_variables_do_not_escape() {
    let (_, stdout, _) = run("x=outer; (x=inner); echo $x", &[]);
    assert_eq!(stdout, "outer\n");
}

#[test]
fn groups_share_state() {
    let (_, stdout, _) = run("{ x=set; }; echo $x", &[]);
    assert_eq!(stdout, "set\n");
}

#[test]
fn prefix_assignments_scoped_to_one_command() {
    // `echo` does not read the environment, so use a variable expansion in a
    // later command to prove the prefix did not stick.
    let (_, stdout, _) = run("x=temp echo hi; echo end$x", &[]);
    assert_eq!(stdout, "hi\nend\n");
}

#[test]
fn grep_finds_and_counts() {
    let files = &[("/hay.txt", "alpha\nbeta\ngamma\n")];
    let (status, stdout, _) = run("grep alpha /hay.txt", files);
    assert_eq!((status, stdout.as_str()), (0, "alpha\n"));
    let (status, _, _) = run("grep absent /hay.txt", files);
    assert_eq!(status, 1);
    let (_, stdout, _) = run("grep -c a /hay.txt", files);
    assert_eq!(stdout, "3\n");
}

#[test]
fn sed_substitutes() {
    let (_, stdout, _) = run("echo hello | sed s/l/L/", &[]);
    assert_eq!(stdout, "heLlo\n");
    let (_, stdout, _) = run("echo hello | sed s/l/L/g", &[]);
    assert_eq!(stdout, "heLLo\n");
}

#[test]
fn tr_translates_and_deletes() {
    let (_, stdout, _) = run("echo hello | tr l x", &[]);
    assert_eq!(stdout, "hexxo\n");
    let (_, stdout, _) = run("echo hello | tr -d l", &[]);
    assert_eq!(stdout, "heo\n");
    let (_, stdout, _) = run("echo abc | tr a-z A-Z", &[]);
    assert_eq!(stdout, "ABC\n");
}

#[test]
fn head_and_tail_slice_lines() {
    let files = &[("/lines.txt", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n")];
    let (_, stdout, _) = run("head -n 2 /lines.txt", files);
    assert_eq!(stdout, "1\n2\n");
    let (_, stdout, _) = run("tail -n 2 /lines.txt", files);
    assert_eq!(stdout, "11\n12\n");
}

#[test]
fn wc_counts_lines_words_chars() {
    let (_, stdout, _) = run("printf 'a b\\nc\\n' | wc", &[]);
    // lines=2, words=3, chars=6
    assert_eq!(stdout, "       2        3        6\n");
}

#[test]
fn ls_lists_a_directory() {
    let (_, stdout, _) = run("ls /dir", &[("/dir/one.txt", ""), ("/dir/two.txt", "")]);
    assert_eq!(stdout, "one.txt\ntwo.txt\n");
}

#[test]
fn ls_reports_missing_paths() {
    let (status, _, stderr) = run("ls /nope", &[]);
    assert_eq!(status, 2);
    assert_eq!(stderr, "ls: /nope: No such file or directory\n");
}

#[test]
fn cp_mv_rm_roundtrip() {
    let fs = fs_with(&[("/src.txt", "payload")]);
    let options = ShellRunOptions::new("/", fs.clone());
    let outcome = run_shell_command(
        "cp /src.txt /dst.txt && mv /dst.txt /moved.txt && rm /src.txt",
        &options,
        &table(),
    );
    assert_eq!(outcome.exit_code, 0);
    assert!(fs.stat("/src.txt").is_none());
    assert_eq!(fs.read_text("/moved.txt").unwrap(), "payload");
}

#[test]
fn mkdir_and_find_walk_trees() {
    let fs = fs_with(&[]);
    let options = ShellRunOptions::new("/", fs);
    let outcome = run_shell_command("mkdir -p /a/b/c && find /a -type d", &options, &table());
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stdout, "/a\n/a/b\n/a/b/c\n");
}

#[test]
fn cat_reads_operands_or_stdin() {
    let (_, stdout, _) = run("cat /x.txt", &[("/x.txt", "file contents\n")]);
    assert_eq!(stdout, "file contents\n");
    let (status, _, stderr) = run("cat /absent.txt", &[]);
    assert_eq!(status, 1);
    assert!(
        stderr.contains("cat: /absent.txt: No such file or directory"),
        "{stderr}"
    );
}

#[test]
fn single_quotes_are_literal() {
    let (_, stdout, _) = run("echo '$x $(no)'", &[]);
    assert_eq!(stdout, "$x $(no)\n");
}

#[test]
fn double_quotes_expand() {
    let (_, stdout, _) = run("x=1; echo \"v$x\"", &[]);
    assert_eq!(stdout, "v1\n");
}

#[test]
fn cut_selects_fields() {
    let (_, stdout, _) = run("printf 'a:b:c\\n' | cut -d : -f 2", &[]);
    assert_eq!(stdout, "b\n");
}

#[test]
fn tee_writes_and_passes_through() {
    let fs = fs_with(&[]);
    let options = ShellRunOptions::new("/", fs.clone());
    let outcome = run_shell_command("echo line | tee /tee.txt", &options, &table());
    assert_eq!(outcome.stdout, "line\n");
    assert_eq!(fs.read_text("/tee.txt").unwrap(), "line\n");
}

#[test]
fn sort_numeric_and_reverse() {
    let (_, stdout, _) = run("printf '10\\n2\\n1\\n' | sort -n", &[]);
    assert_eq!(stdout, "1\n2\n10\n");
    let (_, stdout, _) = run("printf 'a\\nc\\nb\\n' | sort -r", &[]);
    assert_eq!(stdout, "c\nb\na\n");
}
