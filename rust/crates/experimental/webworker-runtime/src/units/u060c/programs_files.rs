//! File and directory utilities of the command table, ported from
//! `packages/experimental/webworker-runtime/src/shell/programs/files.ts`.
//!
//! Listings print one entry per line: nothing here is ever a terminal, so the
//! column layout a real `ls` picks for a tty would only be noise in a tool
//! result.

use std::collections::HashMap;
use std::rc::Rc;

use super::expand::segment_matches;
use super::fs_access::{describe_failure, resolve_in};
use super::options::parse_options;
use super::posix::{basename, dirname, resolve2};
use super::shell_types::{
    ProgramDefect, ShellFileSystem, ShellIo, ShellProgram, ShellState, ShellStats,
};

/// ISO timestamp of one epoch-milliseconds value, the way JavaScript's
/// `new Date(ms).toISOString()` renders it: `YYYY-MM-DDTHH:MM:SS.sssZ`.
pub fn iso_timestamp(mtime_ms: f64) -> String {
    let millis = mtime_ms as i64;
    let seconds = millis.div_euclid(1000);
    let sub = millis.rem_euclid(1000);
    let days = seconds.div_euclid(86400);
    let time_of_day = seconds.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{sub:03}Z",
        time_of_day / 3600,
        (time_of_day % 3600) / 60,
        time_of_day % 60,
    )
}

/// Days since the Unix epoch to a civil date, by Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Format one entry the way `ls -l` does, with the facts the VFS actually holds.
fn long_entry(stats: Option<&ShellStats>, name: &str) -> String {
    let size = format!("{:>8}", stats.map(|s| s.size).unwrap_or(0));
    let modified = iso_timestamp(stats.map(|s| s.mtime_ms).unwrap_or(0.0))
        .replacen('T', " ", 1)
        .chars()
        .take(16)
        .collect::<String>();
    format!(
        "{} {size} {modified} {name}",
        if stats.is_some_and(|s| s.directory) {
            "drwxr-xr-x"
        } else {
            "-rw-r--r--"
        }
    )
}

fn ls(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let operands: Vec<String> = if options.operands.is_empty() {
        vec![".".to_string()]
    } else {
        options.operands.clone()
    };
    let mut status = 0;
    for (index, operand) in operands.iter().enumerate() {
        let path = resolve_in(&state.cwd, operand);
        let stats = fs.stat(&path);
        let Some(stats) = stats else {
            io.err(&format!("ls: {operand}: No such file or directory\n"));
            status = 2;
            continue;
        };
        if operands.len() > 1 {
            io.out(&format!(
                "{}{operand}:\n",
                if index > 0 { "\n" } else { "" }
            ));
        }
        if !stats.directory {
            io.out(&format!(
                "{}\n",
                if options.flags.contains("l") {
                    long_entry(Some(&stats), operand)
                } else {
                    operand.clone()
                }
            ));
            continue;
        }
        let entries = match fs.list(&path) {
            Ok(entries) => entries,
            Err(error) => {
                io.err(&format!("{}\n", describe_failure("ls", operand, &error)));
                status = 2;
                continue;
            }
        };
        for entry in entries
            .iter()
            .filter(|entry| options.flags.contains("a") || !entry.name.starts_with('.'))
        {
            let shown = if options.flags.contains("l") {
                long_entry(fs.stat(&resolve2(&path, &entry.name)).as_ref(), &entry.name)
            } else {
                entry.name.clone()
            };
            io.out(&format!("{shown}\n"));
        }
    }
    Ok(status)
}

fn find(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    // `find` spells multi-letter predicates with one dash, which the shared
    // option parser would read as bundled short flags; this walk reads them.
    let mut roots: Vec<String> = Vec::new();
    let mut name_pattern: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut max_depth: i64 = i64::MAX;
    let words: Vec<String> = argv.iter().skip(1).cloned().collect();
    let mut index = 0;
    while index < words.len() {
        let word = words[index].clone();
        if word == "-name" {
            index += 1;
            name_pattern = words.get(index).cloned();
            index += 1;
            continue;
        }
        if word == "-type" {
            index += 1;
            kind = words.get(index).cloned();
            index += 1;
            continue;
        }
        if word == "-maxdepth" {
            index += 1;
            max_depth = words
                .get(index)
                .and_then(|w| w.parse::<i64>().ok())
                .unwrap_or(i64::MAX);
            index += 1;
            continue;
        }
        if word.starts_with('-') {
            io.err(&format!("find: unsupported predicate {word}\n"));
            return Ok(2);
        }
        roots.push(word);
        index += 1;
    }
    let mut status = 0;
    fn visit(
        path: &str,
        display: &str,
        depth: i64,
        name_pattern: Option<&str>,
        kind: Option<&str>,
        max_depth: i64,
        io: &ShellIo,
        fs: &Rc<dyn ShellFileSystem>,
        status: &mut i32,
    ) {
        let Some(stats) = fs.stat(path) else {
            io.err(&format!("find: {display}: No such file or directory\n"));
            *status = 1;
            return;
        };
        let name_matches =
            name_pattern.is_none_or(|p| segment_matches(p, &basename(display, None), true));
        let kind_matches = kind.is_none_or(|k| (k == "d") == stats.directory);
        if name_matches && kind_matches {
            io.out(&format!("{display}\n"));
        }
        if !stats.directory || depth >= max_depth {
            return;
        }
        if let Ok(entries) = fs.list(path) {
            for entry in entries {
                // `${display === '/' ? '' : display}/${entry.name}`
                let shown = if display == "/" {
                    format!("/{}", entry.name)
                } else {
                    format!("{display}/{}", entry.name)
                };
                visit(
                    &resolve2(path, &entry.name),
                    &shown,
                    depth + 1,
                    name_pattern,
                    kind,
                    max_depth,
                    io,
                    fs,
                    status,
                );
            }
        }
    }
    let roots = if roots.is_empty() {
        vec![".".to_string()]
    } else {
        roots
    };
    for root in roots {
        let path = resolve_in(&state.cwd, &root);
        visit(
            &path,
            &root,
            0,
            name_pattern.as_deref(),
            kind.as_deref(),
            max_depth,
            io,
            fs,
            &mut status,
        );
    }
    Ok(status)
}

fn mkdir(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let mut status = 0;
    for operand in &options.operands {
        if let Err(error) = fs.mkdir(
            &resolve_in(&state.cwd, operand),
            options.flags.contains("p"),
        ) {
            io.err(&format!("{}\n", describe_failure("mkdir", operand, &error)));
            status = 1;
        }
    }
    Ok(status)
}

fn rmdir(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let mut status = 0;
    for operand in &options.operands {
        let path = resolve_in(&state.cwd, operand);
        if fs
            .list(&path)
            .map(|entries| !entries.is_empty())
            .unwrap_or(false)
        {
            io.err(&format!("rmdir: {operand}: Directory not empty\n"));
            status = 1;
            continue;
        }
        if let Err(error) = fs.remove(&path, true, false) {
            io.err(&format!("{}\n", describe_failure("rmdir", operand, &error)));
            status = 1;
        }
    }
    Ok(status)
}

fn rm(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let recursive = options.flags.contains("r") || options.flags.contains("R");
    let force = options.flags.contains("f");
    let mut status = 0;
    for operand in &options.operands {
        let path = resolve_in(&state.cwd, operand);
        let Some(stats) = fs.stat(&path) else {
            if force {
                continue;
            }
            io.err(&format!("rm: {operand}: No such file or directory\n"));
            status = 1;
            continue;
        };
        if stats.directory && !recursive {
            io.err(&format!("rm: {operand}: Is a directory\n"));
            status = 1;
            continue;
        }
        if let Err(error) = fs.remove(&path, recursive, force) {
            io.err(&format!("{}\n", describe_failure("rm", operand, &error)));
            status = 1;
        }
    }
    Ok(status)
}

/// Copy one file or one whole subtree.
fn copy_tree(
    from: &str,
    to: &str,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<(), super::shell_types::ShellFsError> {
    let stats = fs.stat(from);
    if !stats.is_some_and(|s| s.directory) {
        let text = fs.read_text(from)?;
        fs.write_text(to, &text, false)?;
        return Ok(());
    }
    fs.mkdir(to, true)?;
    for entry in fs.list(from)? {
        copy_tree(&resolve2(from, &entry.name), &resolve2(to, &entry.name), fs)?;
    }
    Ok(())
}

/// Resolve the real destination of a copy or move: into a directory, or onto a path.
fn destination_for(target: &str, source: &str, fs: &Rc<dyn ShellFileSystem>) -> String {
    if fs.stat(target).is_some_and(|s| s.directory) {
        resolve2(target, &basename(source, None))
    } else {
        target.to_string()
    }
}

fn cp(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let Some((target, sources)) = options.operands.split_last() else {
        io.err("cp: expected a source and a destination\n");
        return Ok(2);
    };
    if sources.is_empty() {
        io.err("cp: expected a source and a destination\n");
        return Ok(2);
    }
    let target_path = resolve_in(&state.cwd, target);
    let mut status = 0;
    for source in sources {
        let source_path = resolve_in(&state.cwd, source);
        let Some(stats) = fs.stat(&source_path) else {
            io.err(&format!("cp: {source}: No such file or directory\n"));
            status = 1;
            continue;
        };
        if stats.directory && !(options.flags.contains("r") || options.flags.contains("R")) {
            io.err(&format!("cp: {source}: Is a directory\n"));
            status = 1;
            continue;
        }
        let destination = destination_for(&target_path, source, fs);
        if let Err(error) = copy_tree(&source_path, &destination, fs) {
            io.err(&format!("{}\n", describe_failure("cp", source, &error)));
            status = 1;
        }
    }
    Ok(status)
}

fn mv(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let Some((target, sources)) = options.operands.split_last() else {
        io.err("mv: expected a source and a destination\n");
        return Ok(2);
    };
    if sources.is_empty() {
        io.err("mv: expected a source and a destination\n");
        return Ok(2);
    }
    let target_path = resolve_in(&state.cwd, target);
    let mut status = 0;
    for source in sources {
        let destination = destination_for(&target_path, source, fs);
        if let Err(error) = fs.rename(&resolve_in(&state.cwd, source), &destination) {
            io.err(&format!("{}\n", describe_failure("mv", source, &error)));
            status = 1;
        }
    }
    Ok(status)
}

fn touch(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let mut status = 0;
    for operand in &options.operands {
        let path = resolve_in(&state.cwd, operand);
        // Rewriting the existing bytes is what advances the VFS timestamp.
        let contents = match fs.stat(&path) {
            None => String::new(),
            Some(_) => match fs.read_text(&path) {
                Ok(text) => text,
                Err(error) => {
                    io.err(&format!("{}\n", describe_failure("touch", operand, &error)));
                    status = 1;
                    continue;
                }
            },
        };
        if let Err(error) = fs.write_text(&path, &contents, false) {
            io.err(&format!("{}\n", describe_failure("touch", operand, &error)));
            status = 1;
        }
    }
    Ok(status)
}

fn stat(
    argv: &[String],
    io: &ShellIo,
    state: &mut ShellState,
    fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let options = parse_options(argv, &Default::default());
    let mut status = 0;
    for operand in &options.operands {
        let path = resolve_in(&state.cwd, operand);
        let Some(stats) = fs.stat(&path) else {
            io.err(&format!("stat: {operand}: No such file or directory\n"));
            status = 1;
            continue;
        };
        io.out(&format!(
            "{path} {} {} {}\n",
            if stats.directory { "directory" } else { "file" },
            stats.size,
            iso_timestamp(stats.mtime_ms),
        ));
    }
    Ok(status)
}

fn dirname_program(
    argv: &[String],
    io: &ShellIo,
    _state: &mut ShellState,
    _fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    for operand in argv.iter().skip(1) {
        io.out(&format!("{}\n", dirname(operand)));
    }
    Ok(if argv.len() > 1 { 0 } else { 2 })
}

fn basename_program(
    argv: &[String],
    io: &ShellIo,
    _state: &mut ShellState,
    _fs: &Rc<dyn ShellFileSystem>,
) -> Result<i32, ProgramDefect> {
    let Some(path) = argv.get(1) else {
        io.err("basename: expected a path\n");
        return Ok(2);
    };
    io.out(&format!(
        "{}\n",
        basename(path, argv.get(2).map(String::as_str))
    ));
    Ok(0)
}

/// Refuse a utility whose effect the VFS cannot represent at all.
fn unavailable(name: &'static str) -> ShellProgram {
    Rc::new(move |_argv, io, _state, _fs| {
        io.err(&format!("{name}: not available in the worker host\n"));
        Ok(127)
    })
}

fn wrap(
    f: fn(
        &[String],
        &ShellIo,
        &mut ShellState,
        &Rc<dyn ShellFileSystem>,
    ) -> Result<i32, ProgramDefect>,
) -> ShellProgram {
    Rc::new(f)
}

/// The file utilities, keyed by the name a command line uses.
pub fn file_programs() -> HashMap<String, ShellProgram> {
    let mut table: HashMap<String, ShellProgram> = HashMap::new();
    table.insert("ls".to_string(), wrap(ls));
    table.insert("find".to_string(), wrap(find));
    table.insert("mkdir".to_string(), wrap(mkdir));
    table.insert("rmdir".to_string(), wrap(rmdir));
    table.insert("rm".to_string(), wrap(rm));
    table.insert("cp".to_string(), wrap(cp));
    table.insert("mv".to_string(), wrap(mv));
    table.insert("touch".to_string(), wrap(touch));
    table.insert("stat".to_string(), wrap(stat));
    table.insert("dirname".to_string(), wrap(dirname_program));
    table.insert("basename".to_string(), wrap(basename_program));
    // Symbolic links have no representation in the VFS; refusing is honest and
    // keeps a script from believing it created one.
    table.insert("ln".to_string(), unavailable("ln"));
    table.insert("readlink".to_string(), unavailable("readlink"));
    table
}
