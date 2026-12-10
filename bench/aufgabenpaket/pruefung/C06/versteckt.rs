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
fn erlaubte_optionen_in_der_meldung() {
    let (code, out, err) = call(&["status", "--x", "1"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert_eq!(err, "error: unknown argument \"--x\" (allowed: --db)\n");
    let (code, _, err) = call(&["policy", "check", "--regeln", "r"]);
    assert_eq!(code, 1);
    assert_eq!(err, "error: unknown argument \"--regeln\" (allowed: --rules, --action, --flavor)\n");
    let (code, _, err) = call(&["status", "--db"]);
    assert_eq!(code, 1);
    assert_eq!(err, "error: --db needs a value\n");
    let (code, _, err) = call(&["status", "db"]);
    assert_eq!(code, 1);
    assert_eq!(err, "error: unknown argument \"db\" (allowed: --db)\n");
}
