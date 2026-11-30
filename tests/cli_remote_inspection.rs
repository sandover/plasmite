//! Black-box coverage for local and remote pool inspection and destination access.

pub mod support;
use plasmite::api::{LocalClient, PoolOptions, PoolRef};
use support::cli::*;

fn create_pool(directory: &Path, name: &str) {
    std::fs::create_dir_all(directory).expect("pool directory");
    let client = LocalClient::new().with_pool_dir(directory);
    let mut pool = client
        .create_pool(&PoolRef::name(name), PoolOptions::new(1024 * 1024))
        .expect("create pool");
    pool.feed(&json!({"hello": "world"}), plasmite::api::Feed::default())
        .expect("append");
}

fn inspect(home: &Path, args: &[&str]) -> std::process::Output {
    cmd()
        .env("HOME", home)
        .env("APPDATA", home)
        .env_remove("XDG_CONFIG_HOME")
        .args(args)
        .output()
        .expect("inspection command")
}

fn report(output: &std::process::Output) -> Value {
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.stdout.contains(&0x1b),
        "structured output has color"
    );
    serde_json::from_slice(&output.stdout).expect("one JSON document")
}

fn connect(home: &Path, server: &ServeProcess) {
    let mut child = cmd()
        .env("HOME", home)
        .env("APPDATA", home)
        .env_remove("XDG_CONFIG_HOME")
        .args(["access", "connect", &server.remote_url, "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("connect");
    writeln!(
        child.stdin.take().expect("stdin"),
        "{}",
        server.access_key()
    )
    .expect("access key input");
    let output = child.wait_with_output().expect("connection result");
    report(&output);
}

#[test]
fn https_pipe_returns_receipts_for_the_valid_prefix() {
    let temp = tempfile::tempdir().expect("tempdir");
    let directory = temp.path().join("pools");
    let home = temp.path().join("access");
    create_pool(&directory, "pipe");
    let server = ServeProcess::start(&directory);
    connect(&home, &server);
    let url = format!("{}/pipe", server.remote_url);
    let mut feed = cmd()
        .env("HOME", &home)
        .env("APPDATA", &home)
        .env_remove("XDG_CONFIG_HOME")
        .args(["feed", &url, "--format", "json", "--source", "test-pipe"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start piped HTTPS feed");
    feed.stdin.take().unwrap().write_all(
        b"{\"n\":9223372036854775807}\n{\"n\":-9223372036854775808}\n{\"n\":-9223372036854775809}\n{\"n\":4}\n",
    ).unwrap();
    let output = feed.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("-9223372036854775809 at /data/n"));

    let decode = |bytes: &[u8]| -> Vec<Value> {
        serde_json::Deserializer::from_slice(bytes)
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let receipts = decode(&output.stdout);
    assert_eq!(receipts.len(), 2);
    let fetched = inspect(&home, &["fetch", &url, "--after", "1", "--format", "json"]);
    assert!(
        fetched.status.success(),
        "{}",
        String::from_utf8_lossy(&fetched.stderr)
    );
    let messages = decode(&fetched.stdout);
    assert_eq!(messages.len(), 2);
    for (index, (message, receipt)) in messages.iter().zip(&receipts).enumerate() {
        assert_eq!(receipt["seq"], index + 2);
        assert_eq!(message["seq"], receipt["seq"]);
        assert_eq!(message["time"], receipt["time"]);
        assert_eq!(message["meta"]["source"], "test-pipe");
    }
    assert_eq!(messages[0]["data"]["n"], i64::MAX);
    assert_eq!(messages[1]["data"]["n"], i64::MIN);
}

#[test]
fn https_pipe_splits_batches_that_exceed_the_request_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let directory = temp.path().join("pools");
    let home = temp.path().join("access");
    create_pool(&directory, "pipe");
    let server = ServeProcess::start_with_args(&directory, &["--max-body-bytes", "256"]);
    connect(&home, &server);
    let url = format!("{}/pipe", server.remote_url);
    let mut feed = cmd()
        .env("HOME", &home)
        .env("APPDATA", &home)
        .env_remove("XDG_CONFIG_HOME")
        .args(["feed", &url, "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start piped HTTPS feed");
    let input = (0..8)
        .map(|n| format!("{}\n", json!({"n": n, "data": "a".repeat(176)})))
        .collect::<String>();
    feed.stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = feed.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let decode = |bytes: &[u8]| -> Vec<Value> {
        serde_json::Deserializer::from_slice(bytes)
            .into_iter()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let receipts = decode(&output.stdout);
    assert_eq!(receipts.len(), 8);
    let fetched = inspect(&home, &["fetch", &url, "--after", "1", "--format", "json"]);
    assert!(
        fetched.status.success(),
        "{}",
        String::from_utf8_lossy(&fetched.stderr)
    );
    let messages = decode(&fetched.stdout);
    assert_eq!(messages.len(), 8);
    for (n, (receipt, message)) in receipts.iter().zip(messages).enumerate() {
        assert_eq!(receipt["seq"], n + 2);
        assert_eq!(receipt["seq"], message["seq"]);
        assert_eq!(receipt["time"], message["time"]);
        assert_eq!(message["data"], json!({"n": n, "data": "a".repeat(176)}));
    }
}

#[test]
fn loopback_inspection_matches_local_reports() {
    let temp = tempfile::tempdir().expect("tempdir");
    let directory = temp.path().join("pools");
    let home = temp.path().join("access");
    create_pool(&directory, "events.part");
    let server = ServeProcess::start(&directory);
    let local_info = report(&inspect(
        &home,
        &[
            "--dir",
            directory.to_str().unwrap(),
            "pool",
            "info",
            "events.part",
            "--format",
            "json",
        ],
    ));
    let pool_url = format!("{}/events.part", server.local_url);
    let remote_info = report(&inspect(
        &home,
        &[
            "pool", "info", &pool_url, "--format", "json", "--color", "always",
        ],
    ));
    for key in [
        "path",
        "file_size",
        "index_capacity",
        "index_size_bytes",
        "ring_offset",
        "ring_size",
        "bounds",
    ] {
        assert_eq!(local_info[key], remote_info[key], "info field {key}");
    }
    assert_eq!(remote_info["metrics"]["message_count"], 1);
    let local_list = report(&inspect(
        &home,
        &[
            "--dir",
            directory.to_str().unwrap(),
            "pool",
            "list",
            "--format",
            "json",
        ],
    ));
    let remote_list = report(&inspect(
        &home,
        &[
            "pool",
            "list",
            &server.local_url,
            "--format",
            "json",
            "--color",
            "always",
        ],
    ));
    for key in ["name", "path", "file_size", "bounds"] {
        assert_eq!(
            local_list["pools"][0][key], remote_list["pools"][0][key],
            "list field {key}"
        );
    }
    assert_eq!(remote_list["pools"][0]["name"], "events.part");
    assert!(remote_list["pools"][0]["mtime"].is_null());
    let localhost = server.local_url.replace("127.0.0.1", "localhost");
    let localhost_list = report(&inspect(
        &home,
        &["pool", "list", &localhost, "--format", "json"],
    ));
    assert_eq!(localhost_list["pools"], remote_list["pools"]);
    let human_info = inspect(&home, &["pool", "info", &pool_url, "--format", "pretty"]);
    assert!(human_info.status.success());
    assert!(
        String::from_utf8_lossy(&human_info.stdout).contains("Bounds: oldest=1 newest=1 count=1")
    );
    let human_list = inspect(
        &home,
        &["pool", "list", &server.local_url, "--format", "pretty"],
    );
    assert!(human_list.status.success());
    let text = String::from_utf8_lossy(&human_list.stdout);
    assert!(text.contains("NAME") && text.contains("events.part"));
}

#[test]
fn saved_connections_follow_each_server_destination() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("access");
    let first_dir = temp.path().join("first");
    let second_dir = temp.path().join("second");
    create_pool(&first_dir, "alpha");
    create_pool(&second_dir, "beta");
    let first = ServeProcess::start(&first_dir);
    let second = ServeProcess::start(&second_dir);
    connect(&home, &first);
    let unsaved = inspect(
        &home,
        &["pool", "list", &second.remote_url, "--format", "json"],
    );
    assert_eq!(unsaved.status.code(), Some(6));
    let error: Value = serde_json::from_slice(&unsaved.stderr).expect("structured error");
    assert_eq!(error["error"]["kind"], "Permission");
    assert!(
        error["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("access connect")
    );
    connect(&home, &second);
    for (server, name) in [(&first, "alpha"), (&second, "beta")] {
        let list = report(&inspect(
            &home,
            &["pool", "list", &server.remote_url, "--format", "json"],
        ));
        assert_eq!(list["pools"][0]["name"], name);
        let pool_url = format!("{}/{name}", server.remote_url);
        let info = report(&inspect(
            &home,
            &["pool", "info", &pool_url, "--format", "json"],
        ));
        assert_eq!(info["bounds"]["newest"], 1);
        let fetched = report(&inspect(
            &home,
            &[
                "fetch", &pool_url, "1", "--format", "json", "--color", "always",
            ],
        ));
        assert_eq!(fetched["seq"], 1);
        assert_eq!(fetched["data"], json!({"hello": "world"}));
        assert_eq!(fetched["meta"]["tags"], json!([]));
        assert!(fetched["time"].is_string());
        let pretty = inspect(&home, &["fetch", &pool_url, "1", "--format", "pretty"]);
        assert!(pretty.status.success());
        let text = String::from_utf8_lossy(&pretty.stdout);
        assert!(text.contains("world"));
        assert!(
            text.lines().count() > 1,
            "human read should use readable presentation"
        );
    }
}

#[test]
fn inspection_rejects_unsafe_and_misshapen_targets() {
    let home = tempfile::tempdir().expect("tempdir");
    for target in [
        "http://example.com:9700",
        "ftp://localhost:9700",
        "https://localhost:9743/demo",
        "https://localhost:9743/v0/pools",
        "https://localhost:9743/?query=1",
        "https://localhost:9743/#fragment",
        "https://user:password@localhost:9743",
    ] {
        let output = inspect(home.path(), &["pool", "list", target, "--format", "json"]);
        assert_eq!(output.status.code(), Some(2), "target={target}");
        let error: Value = serde_json::from_slice(&output.stderr).expect("structured error");
        assert_eq!(error["error"]["kind"], "Usage", "target={target}");
    }
    for target in [
        "http://example.com:9700/demo",
        "https://localhost:9743/demo/",
        "https://localhost:9743/v0/pools/demo",
        "https://localhost:9743/pools/demo",
        "https://localhost:9743/demo?query=1",
        "https://localhost:9743/demo#fragment",
        "https://localhost:9743/demo%2Fother",
        "https://user:password@localhost:9743/demo",
    ] {
        let output = inspect(home.path(), &["pool", "info", target, "--format", "json"]);
        assert_eq!(output.status.code(), Some(2), "target={target}");
        let error: Value = serde_json::from_slice(&output.stderr).expect("structured error");
        assert_eq!(error["error"]["kind"], "Usage", "target={target}");
    }
}

#[test]
fn remote_missing_pool_preserves_server_error_and_local_mutations_reject_urls() {
    let temp = tempfile::tempdir().expect("tempdir");
    let directory = temp.path().join("pools");
    let home = temp.path().join("access");
    create_pool(&directory, "existing");
    let server = ServeProcess::start(&directory);
    let pool_url = format!("{}/missing", server.local_url);
    let output = inspect(&home, &["pool", "info", &pool_url, "--format", "json"]);
    assert_eq!(output.status.code(), Some(3));
    let error: Value = serde_json::from_slice(&output.stderr).expect("structured error");
    assert_eq!(error["error"]["kind"], "NotFound");
    assert!(
        !error["error"]["hint"]
            .as_str()
            .unwrap_or("")
            .contains("--create")
    );
    for command in ["create", "delete"] {
        let output = inspect(
            &home,
            &[
                "--dir",
                directory.to_str().unwrap(),
                "pool",
                command,
                &pool_url,
                "--format",
                "json",
            ],
        );
        assert_eq!(output.status.code(), Some(2));
        assert!(!directory.join("missing.plasmite").exists());
    }
}

#[test]
fn empty_remote_list_has_one_report_and_correct_human_guidance() {
    let temp = tempfile::tempdir().expect("tempdir");
    let directory = temp.path().join("pools");
    std::fs::create_dir_all(&directory).expect("pool directory");
    let server = ServeProcess::start(&directory);
    let output = report(&inspect(
        temp.path(),
        &["pool", "list", &server.local_url, "--format", "json"],
    ));
    assert_eq!(output, json!({"pools": []}));
    let human = cmd_tty(&["pool", "list", &server.local_url]);
    assert!(human.status.success());
    let text = sanitize_tty_text(&human.stdout);
    assert!(text.contains(&format!("No pools found at {}", server.local_url)));
    assert!(!text.contains("Create one:"));
}
