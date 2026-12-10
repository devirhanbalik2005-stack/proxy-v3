use proxy_policy::path::PathFlavor;

#[test]
fn from_str() {
    assert_eq!("windows".parse::<PathFlavor>(), Ok(PathFlavor::Windows));
    assert_eq!("posix".parse::<PathFlavor>(), Ok(PathFlavor::Posix));
    for falsch in ["Windows", "POSIX", "", " posix", "win"] {
        let e = falsch.parse::<PathFlavor>().expect_err(falsch);
        assert!(e.contains(&format!("{falsch:?}")), "{e}");
    }
}
