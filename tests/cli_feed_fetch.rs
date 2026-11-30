//! Purpose: Feed and fetch black-box CLI integration tests.

pub mod support;
use plasmite::api::{Feed, Pool, PoolOptions};
use support::cli::*;

#[test]
fn feed_with_no_args_prints_help() {
    let output = cmd().args(["feed"]).output().expect("feed");
    assert_eq!(output.status.code(), Some(2));
    let stderr = std::str::from_utf8(&output.stderr).expect("utf8");
    assert!(stderr.contains("Usage: plasmite feed"));
}

#[test]
fn fetch_with_no_args_prints_help() {
    let output = cmd().args(["fetch"]).output().expect("fetch");
    assert_eq!(output.status.code(), Some(2));
    let stderr = std::str::from_utf8(&output.stderr).expect("utf8");
    assert!(stderr.contains("Usage: plasmite fetch"));
}

#[test]
fn feed_source_limit_counts_utf8_bytes() {
    let dir = tempfile::tempdir().unwrap();
    drop(create_fixture_pool(dir.path(), "sources"));
    let feed = |source: &str| {
        cmd()
            .arg("--dir")
            .arg(dir.path())
            .args([
                "--format", "json", "feed", "sources", "{}", "--source", source,
            ])
            .output()
            .unwrap()
    };
    let source = "é".repeat(32);
    let accepted = feed(&source);
    assert!(accepted.status.success(), "{:?}", accepted.stderr);
    let rejected = feed(&(source + "x"));
    assert_eq!(rejected.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("source uses 65 UTF-8 bytes; expected 1 to 64")
    );
    let accepted = feed("sensor");
    assert!(accepted.status.success(), "{:?}", accepted.stderr);
    assert_eq!(
        parse_json(std::str::from_utf8(&accepted.stdout).unwrap())["seq"],
        2
    );
}

#[test]
fn json_feed_checks_signed_integer_bounds_before_publishing() {
    let dir = tempfile::tempdir().unwrap();
    drop(create_fixture_pool(dir.path(), "numbers"));
    let feed = |input: &str| {
        cmd()
            .arg("--dir")
            .arg(dir.path())
            .args([
                "--format",
                "json",
                "feed",
                "numbers",
                "--input-format",
                "json",
                input,
            ])
            .output()
            .unwrap()
    };

    for integer in ["-9223372036854775809", "9223372036854775808"] {
        let input = format!(r#"{{"id/~":[{integer}]}}"#);
        let output = feed(&input);
        assert_eq!(output.status.code(), Some(2));
        let error = parse_error_json(&output.stderr);
        assert_eq!(error["error"]["kind"], "Usage");
        let message = error["error"]["message"].as_str().unwrap();
        assert!(message.contains(integer), "{message}");
        assert!(message.contains("/data/id~1~0/0"), "{message}");
        assert!(message.contains("send it as a string"), "{message}");
    }

    let output = feed(
        r#"{"min":-9223372036854775808,"max":9223372036854775807,"fraction":9223372036854775808.0,"exponent":1e20}"#,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(parse_json_lines(&output.stdout)[0]["seq"], 1);
    let message = fetch_message(dir.path(), "numbers", 1);
    assert_eq!(message["data"]["min"].as_i64(), Some(i64::MIN));
    assert_eq!(message["data"]["max"].as_i64(), Some(i64::MAX));
    assert_eq!(
        message["data"]["fraction"].as_f64(),
        Some(9223372036854775808.0)
    );
    assert_eq!(message["data"]["exponent"].as_f64(), Some(1e20));
}

#[test]
fn json_feed_checks_container_depth_before_publishing() {
    let temp = tempfile::tempdir().expect("tempdir");
    drop(create_fixture_pool(temp.path(), "depth"));
    let feed = |arrays: usize| {
        let data = format!(
            r#"{{"nested":{}0{}}}"#,
            "[".repeat(arrays),
            "]".repeat(arrays)
        );
        cmd()
            .arg("--dir")
            .arg(temp.path())
            .args([
                "--format",
                "json",
                "feed",
                "depth",
                "--input-format",
                "json",
            ])
            .arg(data)
            .output()
            .expect("feed")
    };

    let allowed = feed(30);
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    assert_eq!(
        parse_json(&String::from_utf8_lossy(&allowed.stdout))["seq"],
        1
    );

    let too_deep = feed(31);
    assert_eq!(too_deep.status.code(), Some(2));
    let error = parse_json(&String::from_utf8_lossy(&too_deep.stderr));
    assert_eq!(error["error"]["kind"], "Usage");
    assert_eq!(error["error"]["message"], "invalid text message body");
    assert_eq!(
        parse_json(&String::from_utf8_lossy(&feed(30).stdout))["seq"],
        2
    );
}

#[test]
fn create_feed_fetch_follow_flow() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "--format",
            "json",
            "testpool",
        ])
        .output()
        .expect("create");
    assert!(create.status.success());
    let create_json = parse_json(std::str::from_utf8(&create.stdout).expect("utf8"));
    let created = create_json
        .get("created")
        .and_then(|value| value.as_array())
        .expect("created array")
        .first()
        .expect("first");
    assert_eq!(created.get("name").unwrap().as_str().unwrap(), "testpool");
    assert!(
        created
            .get("path")
            .unwrap()
            .as_str()
            .unwrap()
            .ends_with("testpool.plasmite")
    );
    assert!(created.get("bounds").unwrap().get("oldest").is_none());

    let feed_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "testpool",
            "{\"x\":1}",
            "--tag",
            "ping",
        ])
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(feed_out.status.success());
    let feed_json = parse_json(std::str::from_utf8(&feed_out.stdout).expect("utf8"));
    let seq = feed_json.get("seq").unwrap().as_u64().unwrap();
    assert!(feed_json.get("time").is_some());
    assert_eq!(feed_json.as_object().unwrap().len(), 2);

    let get = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "fetch",
            "testpool",
            &seq.to_string(),
        ])
        .args(["--format", "json"])
        .output()
        .expect("fetch");
    assert!(get.status.success());
    let get_json = parse_json(std::str::from_utf8(&get.stdout).expect("utf8"));
    assert_eq!(get_json.get("seq").unwrap().as_u64().unwrap(), seq);
    assert_eq!(get_json.get("data").unwrap()["x"], 1);
    assert_eq!(get_json["meta"]["tags"][0], "ping");

    let mut follower = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "follow",
            "testpool",
            "--last",
            "1",
            "--format",
            "json",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("follow");
    let stdout = follower.stdout.take().expect("stdout");
    let line = read_line_with_timeout(stdout, Duration::from_secs(2));
    assert!(!line.is_empty(), "expected a line from follow output");
    let follower_json = parse_json(line.trim());
    assert_eq!(follower_json.get("seq").unwrap().as_u64().unwrap(), seq);
    let _ = follower.kill();
    let _ = follower.wait();
}

#[test]
fn feed_stdout_contains_only_sequence_and_time() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "testpool",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let emit_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "testpool",
            "{\"x\":1}",
        ])
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(emit_out.status.success());
    let value = parse_json(std::str::from_utf8(&emit_out.stdout).expect("utf8"));
    assert!(value.get("seq").is_some());
    assert!(value.get("time").is_some());
    assert_eq!(value.as_object().unwrap().len(), 2);
}

#[test]
fn feed_reads_one_json_object_from_redirected_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "demo",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let input_file = temp.path().join("one.json");
    std::fs::write(&input_file, b"{\"x\":1}\n").expect("write input");

    let emit_out = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "feed", "demo"])
        .stdin(File::open(&input_file).expect("open input"))
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(
        emit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_out.stderr)
    );
    let messages = parse_json_lines(&emit_out.stdout);
    assert_eq!(messages.len(), 1);

    let get = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "fetch", "demo", "1"])
        .args(["--format", "json"])
        .output()
        .expect("fetch");
    assert!(get.status.success());
    let value = parse_json(std::str::from_utf8(&get.stdout).expect("utf8"));
    assert_eq!(value["data"]["x"], 1);
}

#[test]
fn feed_file_reads_multiple_json_records() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "demo",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let input_file = temp.path().join("events.jsonl");
    std::fs::write(&input_file, b"{\"x\":1}\n{\"x\":2}\n").expect("write input");

    let emit_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "demo",
            "--input-format",
            "json",
        ])
        .stdin(File::open(&input_file).expect("open input"))
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(
        emit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_out.stderr)
    );
    let messages = parse_json_lines(&emit_out.stdout);
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["seq"], 1);
    assert_eq!(messages[1]["seq"], 2);
    let get_one = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "fetch", "demo", "1"])
        .args(["--format", "json"])
        .output()
        .expect("fetch one");
    assert!(get_one.status.success());
    let first = parse_json(std::str::from_utf8(&get_one.stdout).expect("utf8"));
    assert_eq!(first["data"]["x"], 1);

    let get_two = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "fetch", "demo", "2"])
        .args(["--format", "json"])
        .output()
        .expect("fetch two");
    assert!(get_two.status.success());
    let second = parse_json(std::str::from_utf8(&get_two.stdout).expect("utf8"));
    assert_eq!(second["data"]["x"], 2);
}

#[test]
fn feed_file_auto_handles_multiline_json_data() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "demo",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let input_file = temp.path().join("pretty.json");
    std::fs::write(&input_file, b"{\n  \"x\": 1,\n  \"y\": 2\n}\n").expect("write input");

    let emit_out = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "feed", "demo"])
        .stdin(File::open(&input_file).expect("open input"))
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(
        emit_out.status.success(),
        "{}",
        String::from_utf8_lossy(&emit_out.stderr)
    );
    let messages = parse_json_lines(&emit_out.stdout);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["seq"], 1);

    let get = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "fetch", "demo", "1"])
        .args(["--format", "json"])
        .output()
        .expect("fetch");
    assert!(get.status.success());
    let value = parse_json(std::str::from_utf8(&get.stdout).expect("utf8"));
    assert_eq!(value["data"]["x"], 1);
    assert_eq!(value["data"]["y"], 2);
}

#[test]
fn feed_auto_handles_pretty_json_data() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "demo",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let mut emit_out = cmd()
        .args(["--dir", pool_dir.to_str().unwrap(), "feed", "demo"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .args(["--format", "json"])
        .spawn()
        .expect("feed");
    {
        let stdin = emit_out.stdin.as_mut().expect("stdin");
        stdin
            .write_all(b"{\n  \"x\": 1,\n  \"y\": 2\n}\n")
            .expect("write stdin");
    }
    let output = emit_out.wait_with_output().expect("feed output");
    assert!(output.status.success());
    let lines = parse_json_lines(&output.stdout);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].get("seq").is_some());
    let fetched = fetch_output(&pool_dir, "demo", "1", &["--format", "json"]);
    assert!(fetched.status.success());
    assert_eq!(
        parse_json_lines(&fetched.stdout)[0]["data"],
        json!({"x": 1, "y": 2})
    );
}

#[test]
fn feed_json_format_accepts_pretty_json_data() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "demo",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let mut emit_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "demo",
            "--input-format",
            "json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .args(["--format", "json"])
        .spawn()
        .expect("feed");
    {
        let stdin = emit_out.stdin.as_mut().expect("stdin");
        stdin
            .write_all(b"{\n  \"x\": 1,\n  \"y\": 2\n}\n")
            .expect("write stdin");
    }
    let output = emit_out.wait_with_output().expect("feed output");
    assert!(output.status.success());
    let lines = parse_json_lines(&output.stdout);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].get("seq").is_some());
    let fetched = fetch_output(&pool_dir, "demo", "1", &["--format", "json"]);
    assert!(fetched.status.success());
    assert_eq!(
        parse_json_lines(&fetched.stdout)[0]["data"],
        json!({"x": 1, "y": 2})
    );
}

#[test]
fn emit_create_flag_creates_missing_pool() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let emit_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "autopool",
            "{\"x\":1}",
            "--create",
        ])
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(emit_out.status.success());
    let value = parse_json(std::str::from_utf8(&emit_out.stdout).expect("utf8"));
    assert!(value.get("seq").is_some());

    let pool_path = pool_dir.join("autopool.plasmite");
    assert!(pool_path.exists());
}

#[test]
fn emit_missing_pool_hint_suggests_create() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools with spaces");

    let output = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "missing",
            "{\"x\":1}",
        ])
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert_eq!(output.status.code(), Some(3));

    let err = parse_error_json(&output.stderr);
    let inner = err.get("error").and_then(|v| v.as_object()).expect("error");
    assert_eq!(inner.get("kind").and_then(|v| v.as_str()), Some("NotFound"));
    let hint = inner.get("hint").and_then(|v| v.as_str()).unwrap_or("");
    assert!(hint.contains("--create"));
    assert_eq!(
        inner["path"],
        pool_dir.join("missing.plasmite").to_str().unwrap()
    );
    assert!(!pool_dir.exists());
}

#[test]
fn remote_feed_creates_missing_pool_and_copies_a_message() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");
    std::fs::create_dir(&pool_dir).unwrap();

    let server = ServeProcess::start(&pool_dir);
    let access_home = temp.path().join("access-home");
    let mut connect = cmd()
        .args(["access", "connect", &server.remote_url])
        .env("HOME", &access_home)
        .env("APPDATA", &access_home)
        .env_remove("XDG_CONFIG_HOME")
        .stdin(std::process::Stdio::piped())
        .args(["--format", "json"])
        .spawn()
        .expect("connect");
    use std::io::Write;
    writeln!(
        connect.stdin.take().expect("stdin"),
        "{}",
        server.access_key()
    )
    .expect("key");
    let connect = connect.wait_with_output().expect("connect output");
    assert!(connect.status.success());
    let pool_url = format!("{}/demo", server.base_url);
    let emit_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            &pool_url,
            "--create",
            "{\"x\":1}",
            "--tag",
            "ping",
        ])
        .env("HOME", &access_home)
        .env("APPDATA", &access_home)
        .env_remove("XDG_CONFIG_HOME")
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(emit_out.status.success());
    let value = parse_json(std::str::from_utf8(&emit_out.stdout).expect("utf8"));
    assert_eq!(value.get("seq").and_then(|v| v.as_u64()), Some(1));
    let fetch = |seq| {
        let result = cmd()
            .args(["fetch", &pool_url, seq, "--format", "json"])
            .env("HOME", &access_home)
            .env("APPDATA", &access_home)
            .env_remove("XDG_CONFIG_HOME")
            .output()
            .expect("fetch remote message");
        assert!(result.status.success(), "{result:?}");
        parse_json_lines(&result.stdout).pop().unwrap()
    };
    let value = fetch("1");
    assert!(value["data"].is_object());
    assert_eq!(value["meta"]["tags"], json!(["ping"]));
    let copied = cmd()
        .args(["feed", &pool_url, &value.to_string(), "--format", "json"])
        .env("HOME", &access_home)
        .env("APPDATA", &access_home)
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("copy remote message");
    assert!(
        copied.status.success(),
        "{}",
        String::from_utf8_lossy(&copied.stderr)
    );
    let receipt = parse_json(std::str::from_utf8(&copied.stdout).unwrap());
    assert_eq!(receipt["seq"], 2);
    let message = fetch("2");
    assert_eq!(message["data"], value["data"]);
    assert_eq!(message["meta"], value["meta"]);
}

#[test]
fn emit_remote_url_rejects_api_shaped_path() {
    let output = cmd()
        .args([
            "feed",
            "http://localhost:9170/v0/pools/demo/append",
            "{\"x\":1}",
        ])
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(!output.status.success());
    let err = parse_error_json(&output.stderr);
    assert_eq!(
        err.get("error")
            .and_then(|v| v.get("kind"))
            .and_then(|v| v.as_str()),
        Some("Usage")
    );
}

#[test]
fn emit_remote_url_rejects_trailing_slash() {
    let output = cmd()
        .args(["feed", "http://localhost:9170/demo/", "{\"x\":1}"])
        .args(["--format", "json"])
        .output()
        .expect("feed");
    assert!(!output.status.success());
    let err = parse_error_json(&output.stderr);
    assert_eq!(
        err.get("error")
            .and_then(|v| v.get("kind"))
            .and_then(|v| v.as_str()),
        Some("Usage")
    );
}

#[test]
fn feed_streams_json_values_from_stdin() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");

    let create = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "pool",
            "create",
            "testpool",
        ])
        .args(["--format", "json"])
        .output()
        .expect("create");
    assert!(create.status.success());

    let mut emit_out = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "feed",
            "testpool",
            "--input-format",
            "json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .args(["--format", "json"])
        .spawn()
        .expect("feed");
    {
        let stdin = emit_out.stdin.as_mut().expect("stdin");
        stdin
            .write_all(b"{\"x\":1}\n{\"x\":2}")
            .expect("write stdin");
    }
    let output = emit_out.wait_with_output().expect("feed output");
    assert!(output.status.success());
    let lines = parse_json_lines(&output.stdout);
    assert_eq!(lines.len(), 2);
    assert!(lines[0].get("seq").is_some());
    assert!(lines[1].get("seq").is_some());
    assert_eq!(lines[0]["seq"], 1);
    assert_eq!(lines[1]["seq"], 2);

    let mut follower = cmd()
        .args([
            "--dir",
            pool_dir.to_str().unwrap(),
            "follow",
            "testpool",
            "--last",
            "2",
            "--format",
            "json",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("follow");
    let stdout = follower.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut follower_lines = Vec::new();
    for _ in 0..2 {
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read line");
        assert!(read > 0, "expected a line from follow output");
        follower_lines.push(parse_json(line.trim()));
    }
    let _ = follower.kill();
    let _ = follower.wait();
    assert_eq!(follower_lines.len(), 2);
    assert_eq!(follower_lines[0].get("data").unwrap()["x"], 1);
    assert_eq!(follower_lines[1].get("data").unwrap()["x"], 2);
}

fn create_fixture_pool(pool_dir: &Path, name: &str) -> Pool {
    std::fs::create_dir_all(pool_dir).expect("pool directory");
    Pool::create(
        pool_dir.join(format!("{name}.plasmite")),
        PoolOptions::new(1024 * 1024),
    )
    .expect("create fixture pool")
}

fn fetch_output(pool_dir: &Path, pool: &str, seq: &str, options: &[&str]) -> std::process::Output {
    let mut command = cmd();
    command
        .arg("--dir")
        .arg(pool_dir)
        .args(["fetch", pool, seq])
        .args(options);
    command.output().expect("fetch")
}

#[test]
fn fetch_defaults_to_json_and_pretty_is_explicit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let pool_dir = temp.path().join("pools");
    let mut pool = create_fixture_pool(&pool_dir, "source");
    pool.feed(
        &json!({"text": "before\0after\nnext line"}),
        Feed::new().tags(["fixture"]),
    )
    .unwrap();
    drop(pool);

    let default = fetch_output(&pool_dir, "source", "1", &[]);
    let pretty = fetch_output(&pool_dir, "source", "1", &["--format", "pretty"]);
    assert!(default.status.success());
    assert!(pretty.status.success());
    let readable = parse_json(std::str::from_utf8(&default.stdout).expect("readable utf8"));
    assert_eq!(readable["seq"], 1);
    assert_eq!(readable["data"]["text"], "before\0after\nnext line");
    let pretty_value = parse_json(std::str::from_utf8(&pretty.stdout).expect("pretty utf8"));
    assert_eq!(pretty_value, readable);
    assert!(pretty.stdout.iter().filter(|byte| **byte == b'\n').count() > 1);

    let format_json = fetch_output(&pool_dir, "source", "1", &["--format", "json"]);
    assert!(format_json.status.success());
    let machine = parse_json(std::str::from_utf8(&format_json.stdout).expect("json utf8"));
    assert_eq!(machine["meta"]["tags"], json!(["fixture"]));
}

#[test]
fn removed_binary_formats_fail_without_creating_a_pool() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("pools");
    for option in ["binary", "binary-raw"] {
        for flag in ["--input-format", "--format"] {
            let output = cmd()
                .arg("--dir")
                .arg(&directory)
                .args(["feed", "missing", "--create", flag, option])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2));
            assert!(!directory.exists());
        }
    }
}

#[test]
fn remote_and_udp_feed_reject_create_size_without_waiting_for_a_server() {
    for target in ["http://localhost:9170/demo", "udp://127.0.0.1:9701/demo"] {
        let output = cmd()
            .args([
                "feed",
                target,
                "--create-size",
                "64K",
                "{}",
                "--format",
                "json",
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(parse_error_json(&output.stderr)["error"]["kind"], "Usage");
    }
}
