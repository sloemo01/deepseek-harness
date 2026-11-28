#![cfg(unix)]

use dsh_host::{
    lifecycle::Generation,
    supervisor::{HostLaunch, HostProcess},
};
use std::ffi::OsString;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn status(url: &str, cookie: Option<&str>) -> String {
    let address = url.strip_prefix("http://").unwrap();
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let cookie = cookie.map_or(String::new(), |cookie| format!("Cookie: {cookie}\r\n"));
    let request = format!(
        "POST /api/missing HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n{cookie}Connection: close\r\n\r\n{{}}"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response.lines().next().unwrap_or_default().to_owned()
}

async fn rpc(url: &str, cookie: &str, method: &str, args: serde_json::Value) -> serde_json::Value {
    let address = url.strip_prefix("http://").unwrap();
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let body = serde_json::json!({
        "type": "client-request",
        "rpcId": "integration-rpc",
        "method": method,
        "payload": { "args": args }
    })
    .to_string();
    let request = format!(
        "POST /api/{method} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(
        response.starts_with("HTTP/1.1 200"),
        "unexpected RPC status: {response}"
    );
    let body = response.split("\r\n\r\n").nth(1).unwrap_or_default();
    serde_json::from_str(body).expect("RPC body is JSON")
}

#[tokio::test]
#[ignore = "requires a packaged dsh runtime installation; sparse rust checkouts only carry crates"]
async fn supervised_desktop_host_authenticates_and_stops_gracefully() {
    let root = std::env::temp_dir().join(format!("dsh-desktop-host-test-{}", uuid::Uuid::new_v4()));
    let runtime_dir = root.join("install");
    let project_dir = root.join("project");
    std::fs::create_dir_all(&runtime_dir).unwrap();
    std::fs::write(
        runtime_dir.join("package.json"),
        r#"{"name":"@deepseek-ai/dsh","version":"0.0.0","dependencies":{}}
"#,
    )
    .unwrap();
    dsh_host::desktop_runtime::ensure_project_profile(&project_dir).unwrap();
    let launch = HostLaunch {
        program: env!("CARGO_BIN_EXE_dsh").into(),
        args: vec![
            "desktop-host".into(),
            runtime_dir.clone().into_os_string(),
            project_dir.clone().into_os_string(),
        ],
        env: vec![(OsString::from("HOME"), root.join("home").into_os_string())],
        cwd: None,
    };
    let host = HostProcess::spawn(&launch, Generation::FIRST, None).unwrap();
    let ready = tokio::time::timeout(Duration::from_secs(20), host.ready())
        .await
        .unwrap()
        .unwrap();
    assert!(ready.url.starts_with("http://127.0.0.1:"));
    assert!(status(&ready.url, None).await.contains(" 401 "));
    assert!(
        !status(&ready.url, Some(&ready.authentication_cookie))
            .await
            .contains(" 401 ")
    );
    let settings = rpc(
        &ready.url,
        &ready.authentication_cookie,
        "settings/describe",
        serde_json::json!([]),
    )
    .await;
    assert_eq!(settings["rpcId"], "integration-rpc");
    assert_eq!(
        settings["result"]["ok"], true,
        "settings failed: {settings}"
    );
    let sessions = rpc(
        &ready.url,
        &ready.authentication_cookie,
        "session/list",
        serde_json::json!({ "_request": { "limit": 20 } }),
    )
    .await;
    assert_eq!(sessions["rpcId"], "integration-rpc");
    assert_eq!(
        sessions["result"]["ok"], true,
        "session/list failed: {sessions}"
    );
    let inspection = host.inspect_quit().await.unwrap();
    assert!(!inspection.active_tasks && !inspection.scheduled_tasks);
    host.stop(true).await.unwrap();
    assert!(host.inspect_quit().await.is_err());
}
