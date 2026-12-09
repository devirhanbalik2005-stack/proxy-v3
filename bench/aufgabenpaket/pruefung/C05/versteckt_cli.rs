use proxy_cli::run;

fn call(args: &[&str]) -> (i32, String, String) {
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[test]
fn flavor_in_der_cli() {
    let dir = tempfile::tempdir().expect("tempdir");
    let rules = dir.path().join("r.toml");
    std::fs::write(&rules, "version = 1\n").expect("rules");
    let action = dir.path().join("a.json");
    std::fs::write(
        &action,
        r#"{"principal":{"type":"agent","name":"coder"},"category":"network","target":"example.org:443"}"#,
    )
    .expect("action");
    let r = rules.to_string_lossy().into_owned();
    let a = action.to_string_lossy().into_owned();
    let (code, _, err) = call(&["policy", "check", "--rules", &r, "--action", &a, "--flavor", "dos"]);
    assert_eq!(code, 1);
    assert_eq!(err, "error: unknown flavor \"dos\"\n");
    assert_eq!(call(&["policy", "check", "--rules", &r, "--action", &a, "--flavor", "posix"]).0, 3);
    assert_eq!(call(&["policy", "check", "--rules", &r, "--action", &a, "--flavor", "windows"]).0, 3);
}
