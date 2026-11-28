//! Filesystem and archive behavior tests for the release installer.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use flate2::Compression;
use flate2::write::GzEncoder;

use super::*;

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("dsh-dingtalk-{name}-{}", Uuid::new_v4()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn write_octal(header: &mut [u8], offset: usize, length: usize, value: u64) {
    let text = format!("{:0width$o}", value, width = length - 1);
    header[offset..offset + length - 1].copy_from_slice(text.as_bytes());
}

fn tar_header(name: &str, size: usize, mode: u32, directory: bool) -> [u8; 512] {
    assert!(name.len() <= 100);
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    write_octal(&mut header, 100, 8, u64::from(mode));
    write_octal(&mut header, 108, 8, 0);
    write_octal(&mut header, 116, 8, 0);
    write_octal(&mut header, 124, 12, size as u64);
    write_octal(&mut header, 136, 12, 0);
    for byte in &mut header[148..156] {
        *byte = b' ';
    }
    header[156] = if directory { b'5' } else { b'0' };
    header[257..262].copy_from_slice(b"ustar");
    header[263..265].copy_from_slice(b"00");
    let checksum: u64 = header.iter().map(|byte| u64::from(*byte)).sum();
    header[148..154].copy_from_slice(format!("{checksum:06o}").as_bytes());
    header[154] = 0;
    header[155] = b' ';
    header
}

fn tar_gz(files: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut tar = vec![];
    for (name, bytes, mode) in files {
        tar.extend_from_slice(&tar_header(name, bytes.len(), *mode, false));
        tar.extend_from_slice(bytes);
        let padding = bytes.len() % 512;
        if padding != 0 {
            tar.resize(tar.len() + 512 - padding, 0);
        }
    }
    tar.resize(tar.len() + 1024, 0);
    let mut encoder = GzEncoder::new(vec![], Compression::default());
    encoder.write_all(&tar).unwrap();
    encoder.finish().unwrap()
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn zip_stored(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = vec![];
    let mut central = vec![];
    for (name, bytes) in files {
        let offset = out.len() as u32;
        push_u32(&mut out, 0x0403_4b50);
        push_u16(&mut out, 20);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, bytes.len() as u32);
        push_u32(&mut out, bytes.len() as u32);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, bytes.len() as u32);
        push_u32(&mut central, bytes.len() as u32);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    push_u32(&mut out, 0x0605_4b50);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, files.len() as u16);
    push_u16(&mut out, files.len() as u16);
    push_u32(&mut out, central_size);
    push_u32(&mut out, central_offset);
    push_u16(&mut out, 0);
    out
}

#[cfg(unix)]
fn make_exec(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, "#!/bin/sh\necho fixture\n").unwrap();
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions).unwrap();
}

#[cfg(not(unix))]
fn make_exec(path: &Path) {
    fs::write(path, "fixture").unwrap();
}

#[test]
fn tar_gz_extracts_executable_and_mode() {
    let into = temp_dir("tar");
    let archive = tar_gz(&[
        ("dws", b"#!/bin/sh\necho ok\n", 0o755),
        ("NOTICE", b"notice", 0o644),
    ]);
    unpack_tar_gz(&archive, &into).unwrap();
    assert_eq!(
        fs::read_to_string(into.join("dws")).unwrap(),
        "#!/bin/sh\necho ok\n"
    );
    assert!(is_executable(&into.join("dws")));
    assert_eq!(fs::read_to_string(into.join("NOTICE")).unwrap(), "notice");
    let _ = remove_force(&into);
}

#[test]
fn unpack_skills_keeps_only_multi_license_and_notice() {
    let into = temp_dir("skills");
    let zip = zip_stored(&[
        ("multi/dingtalk-fixture/SKILL.md", b"# fixture"),
        ("multi/dingtalk-fixture/scripts/run.py", b"print(1)"),
        ("mono/SKILL.md", b"# mono"),
        ("LICENSE", b"license"),
        ("NOTICE", b"notice"),
        ("README.md", b"readme"),
    ]);
    unpack_skills(&zip, &into).unwrap();
    assert_eq!(
        fs::read_to_string(into.join("dingtalk-fixture/SKILL.md")).unwrap(),
        "# fixture"
    );
    assert_eq!(
        fs::read_to_string(into.join("dingtalk-fixture/scripts/run.py")).unwrap(),
        "print(1)"
    );
    assert_eq!(fs::read_to_string(into.join("LICENSE")).unwrap(), "license");
    assert!(!into.join("mono").exists());
    assert!(!into.join("README.md").exists());
    let _ = remove_force(&into);
}

#[test]
fn unpack_skills_refuses_unsafe_paths() {
    for name in [
        "multi/../escape.md",
        "multi//empty.md",
        "multi/./dot.md",
        "multi/back\\slash.md",
    ] {
        let into = temp_dir("unsafe");
        let zip = zip_stored(&[(name, b"unsafe")]);
        let failure = unpack_skills(&zip, &into).unwrap_err();
        assert_eq!(
            failure.message,
            format!("dingtalk: dws-skills.zip holds the unsafe path {name}")
        );
        let _ = remove_force(&into);
    }
}

#[test]
fn configured_release_publishes_digest_addressed_skill_root() {
    let root = temp_dir("configured");
    let home = root.join("home");
    let bin = root.join("bin");
    let skills = root.join("skills");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(skills.join("dingtalk-shared")).unwrap();
    fs::write(skills.join("dingtalk-shared/SKILL.md"), "# Fixture guide").unwrap();
    make_exec(&bin.join(host_executable_file_name()));
    let release = DwsRelease::new(
        DwsReleaseOptions {
            bin_dir: Some(bin.clone()),
            skills_dir: Some(skills.clone()),
            release_urls: vec![],
            release_timeout_ms: 5_000,
            profile: Some(DingtalkProfile {
                home: home.clone(),
                name: "web".into(),
            }),
        },
        Arc::new(NoopLogger),
    )
    .unwrap();
    assert!(release.installed());
    assert!(
        release
            .skill_root
            .starts_with(home.join("cache/dingtalk/web"))
    );
    assert_eq!(
        fs::read_to_string(release.skill_root.join("dingtalk/SKILL.md")).unwrap(),
        SKILL_ENTRY
    );
    assert_eq!(
        fs::read_link(release.skill_root.join("dingtalk/guides")).unwrap(),
        skills
    );
    let _ = remove_force(&root);
}

struct NeverAbort;
impl DingtalkAbortSignal for NeverAbort {
    fn aborted(&self) -> bool {
        false
    }
}

fn serve_once(body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).unwrap();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
    });
    format!("http://127.0.0.1:{port}/mirror")
}

fn pinned(name: &str, data: &[u8]) -> DwsArchive {
    DwsArchive {
        name: name.into(),
        bytes: data.len() as u64,
        sha256: sha256_hex(data),
    }
}

#[dsh_prelude::tokio::test]
async fn downloads_verifies_and_publishes_tar_executable() {
    let root = temp_dir("download");
    let home = root.join("home");
    let skills = root.join("skills");
    fs::create_dir_all(skills.join("dingtalk-shared")).unwrap();
    let executable = tar_gz(&[("dws", b"#!/bin/sh\necho downloaded\n", 0o755)]);
    let prefix = serve_once(executable.clone());
    let manifest = DwsReleaseManifest {
        version: "9.9.9".into(),
        archives: BTreeMap::from([(
            host_platform_key(),
            pinned("dws-fixture.tar.gz", &executable),
        )]),
        skills: pinned("dws-skills.zip", &[]),
    };
    let release = DwsRelease::with_manifest(
        DwsReleaseOptions {
            bin_dir: None,
            skills_dir: Some(skills),
            release_urls: vec![prefix],
            release_timeout_ms: 5_000,
            profile: Some(DingtalkProfile {
                home,
                name: "web".into(),
            }),
        },
        Arc::new(NoopLogger),
        manifest,
    )
    .unwrap();
    release.install(&NeverAbort).await.unwrap();
    assert!(release.installed());
    assert_eq!(
        fs::read_to_string(release.directory.join(host_executable_file_name())).unwrap(),
        "#!/bin/sh\necho downloaded\n"
    );
    let _ = remove_force(&root);
}

#[test]
fn prune_deletes_only_unused_published_entries_from_profile_cache() {
    let root = temp_dir("prune");
    let home = root.join("home");
    let owned = home.join("cache/dingtalk/web");
    let bin = root.join("bin");
    let skills = root.join("skills");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(skills.join("dingtalk-shared")).unwrap();
    make_exec(&bin.join(host_executable_file_name()));
    for name in [
        "dws-1.0.0-test",
        "dws-skills-1.0.0",
        "skill-0123456789abcdef",
    ] {
        fs::create_dir_all(owned.join(name)).unwrap();
    }
    fs::create_dir_all(owned.join("notes")).unwrap();
    fs::create_dir_all(owned.join(".dws-staging")).unwrap();
    let release = DwsRelease::new(
        DwsReleaseOptions {
            bin_dir: Some(bin),
            skills_dir: Some(skills),
            release_urls: vec![],
            release_timeout_ms: 5_000,
            profile: Some(DingtalkProfile {
                home,
                name: "web".into(),
            }),
        },
        Arc::new(NoopLogger),
    )
    .unwrap();
    dsh_prelude::tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(release.prune());
    let mut entries = fs::read_dir(&owned)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    entries.sort();
    let current = release
        .skill_root
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        entries,
        vec![".dws-staging".to_string(), "notes".to_string(), current]
    );
    let _ = remove_force(&root);
}

#[derive(Default)]
struct CaptureLogger {
    warnings: Mutex<Vec<(String, Option<String>)>>,
}
impl DingtalkLogger for CaptureLogger {
    fn warn(&self, message: &str, error: Option<&str>) {
        self.warnings
            .lock()
            .unwrap()
            .push((message.to_string(), error.map(str::to_string)));
    }
}

fn serve_response(status: u16, body: Vec<u8>, content_length: Option<usize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).unwrap();
        let length = content_length
            .map(|length| format!("content-length: {length}\r\n"))
            .unwrap_or_default();
        let response = format!(
            "HTTP/1.1 {status} STATUS\r\ncontent-type: application/octet-stream\r\n{length}connection: close\r\n\r\n"
        );
        stream.write_all(response.as_bytes()).unwrap();
        stream.write_all(&body).unwrap();
    });
    format!("http://127.0.0.1:{port}/mirror")
}

#[dsh_prelude::tokio::test]
async fn download_failure_names_all_urls_and_keeps_cause() {
    let root = temp_dir("download-failure");
    let skills = root.join("skills");
    fs::create_dir_all(skills.join("dingtalk-shared")).unwrap();
    let executable = tar_gz(&[("dws", b"fixture", 0o755)]);
    let prefix = serve_response(204, vec![], None);
    let manifest = DwsReleaseManifest {
        version: "9.9.9".into(),
        archives: BTreeMap::from([(
            host_platform_key(),
            pinned("dws-fixture.tar.gz", &executable),
        )]),
        skills: pinned("dws-skills.zip", &[]),
    };
    let logger = Arc::new(CaptureLogger::default());
    let release = DwsRelease::with_manifest(
        DwsReleaseOptions {
            bin_dir: None,
            skills_dir: Some(skills),
            release_urls: vec![prefix],
            release_timeout_ms: 5_000,
            profile: Some(DingtalkProfile {
                home: root.join("home"),
                name: "web".into(),
            }),
        },
        logger.clone(),
        manifest,
    )
    .unwrap();
    let failure = release.install(&NeverAbort).await.unwrap_err();
    assert_eq!(
        failure.message,
        "dingtalk: could not download dws-fixture.tar.gz of dws 9.9.9 from any release URL"
    );
    assert!(
        failure
            .cause
            .as_deref()
            .is_some_and(|cause| cause.contains("returned HTTP 204 with no content length"))
    );
    let warnings = logger.warnings.lock().unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings[0]
            .0
            .starts_with("dingtalk: downloading dws-fixture.tar.gz from http://127.0.0.1:")
    );
    assert_eq!(
        warnings[1].0,
        "dingtalk: could not install dws and its skills"
    );
    let _ = remove_force(&root);
}
