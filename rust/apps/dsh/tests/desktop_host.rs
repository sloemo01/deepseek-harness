#![cfg(unix)]

use dsh_host::{
    lifecycle::Generation,
    supervisor::{HostLaunch, HostProcess},
};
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

#[tokio::test]
async fn supervised_desktop_host_authenticates_and_stops_gracefully() {
    let launch = HostLaunch {
        program: env!("CARGO_BIN_EXE_dsh").into(),
        args: vec!["desktop-host".into()],
        env: Vec::new(),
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
    let inspection = host.inspect_quit().await.unwrap();
    assert!(!inspection.active_tasks && !inspection.scheduled_tasks);
    host.stop(true).await.unwrap();
    assert!(host.inspect_quit().await.is_err());
}
