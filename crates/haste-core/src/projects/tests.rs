use super::*;

#[test]
fn normalizes_clone_addresses_without_leaking_credentials() {
    let credentialed = "https://token:secret@GitHub.com:443/Studio/Fast-UI.git/";
    assert_eq!(
        remote::from_config(&format!("[remote \"origin\"]\nurl = {credentialed}"))
            .unwrap()
            .as_str(),
        "https://github.com/Studio/Fast-UI"
    );
    assert!(validate_alias("Fast UI", credentialed).is_err());
    for address in [
        "https://GitHub.com:443/Studio/Fast-UI.git/",
        "git@github.com:Studio/Fast-UI.git",
        "ssh://git@github.com:22/Studio/Fast-UI",
        "ssh://git@ssh.github.com:443/Studio/Fast-UI.git",
    ] {
        assert_eq!(
            validate_alias("Fast UI", address).unwrap(),
            "https://github.com/Studio/Fast-UI"
        );
    }
    assert_eq!(
        validate_alias("shell", "git@gitlab.com:studio/tools/shell.git").unwrap(),
        "https://gitlab.com/studio/tools/shell"
    );
}

#[test]
fn rejects_lookalikes_ambiguous_paths_and_non_project_routes() {
    for address in [
        "https://github.com.example.org/team/repo",
        "https://github.com@other.example/team/repo",
        "https://github.com:444/team/repo",
        "https://github.com/team/repo?token=secret",
        "https://github.com/team/repo#secret",
        "https://github.com/team/repo/issues",
        "https://github.com/settings/profile",
        "https://github.com/team%2frepo/other",
        "https://github.com/team/../other/repo",
        "https://github.com/team/repo.git.git",
        "https://gitlab.com/team/repo/-/tree/main",
        "https://github.com/team/\\repo",
        "file:///C:/repo.git",
        "git@localhost:team/repo",
        "ext::cmd /c secret",
    ] {
        let error = validate_alias("test", address).unwrap_err();
        assert!(!error.message.contains("secret"));
    }
    for name in ["...", "---", "https://github.com", "x\ny"] {
        assert!(validate_alias(name, "https://github.com/team/repo").is_err());
    }
}

#[test]
fn chooses_literal_fetch_url_and_refuses_conflicting_or_unsafe_origins() {
    let upstream = "[remote \"upstream\"]\n url = git@github.com:base/tool.git\n";
    let origin = "[Remote \"origin\"]\r\n URL = \"git@github.com:fork/tool.git\"\r\n pushurl = git@github.com:other/tool.git\n";
    let config = format!("[include]\n path = ../untrusted\n{upstream}{origin}");
    assert_eq!(
        remote::from_config(&config).unwrap().as_str(),
        "https://github.com/fork/tool"
    );
    assert_eq!(
        remote::from_config(upstream).unwrap().as_str(),
        "https://github.com/base/tool"
    );
    for tail in [
        "[remote \"other\"]\n url = git@github.com:other/tool.git",
        "[remote \"origin\"]\n url = file:///bad",
        "[remote \"origin\"]\n url = git@github.com:a/b\n url = git@github.com:c/d",
        "[core]\n value = foo\\\n[remote \"origin\"]\n url = git@github.com:a/b",
    ] {
        assert!(remote::from_config(&format!("{upstream}{tail}")).is_none());
    }
}

#[test]
fn duplicate_checkouts_are_not_ambiguous_but_forks_are() {
    let mut index = Index::default();
    let original = remote::project_page("git@github.com:team/fast-ui.git").unwrap();
    index.repository(Some("first"), original.clone());
    index.repository(Some("second"), original.clone());
    assert_eq!(index.lookup("fastui", "fast ui").unwrap(), original);
    index.repository(
        Some("fork"),
        remote::project_page("git@github.com:fork/fast_ui.git").unwrap(),
    );
    index.repository(None, original.clone());
    assert!(index.lookup("fastui", "fast ui").is_err());
    assert_eq!(index.lookup("first", "first").unwrap(), original);
}

#[test]
fn spoken_aliases_preserve_order_and_fail_the_whole_request_on_collision() {
    let mut settings = Settings::default();
    settings
        .repo_aliases
        .insert("comp-i".into(), "git@github.com:team/companion.git".into());
    settings
        .repo_aliases
        .insert("haste".into(), "https://codeberg.org/team/voice".into());
    let names = ["Comp I".into(), "HASTE".into()];
    let pages = resolve(&names, &settings).unwrap();
    assert_eq!(pages[0].as_str(), "https://github.com/team/companion");
    assert_eq!(pages[1].as_str(), "https://codeberg.org/team/voice");
    settings
        .repo_aliases
        .insert("h.a.s.t.e".into(), "https://github.com/team/other".into());
    assert!(resolve(&names, &settings).is_err());
}

#[test]
#[ignore = "opt in to local discovery; never opens tabs or prints project URLs"]
fn discover_compi_and_haste() {
    let settings = Settings::default();
    for name in ["Compi", "Haste"] {
        let resolved = resolve(&[name.to_owned()], &settings).is_ok();
        eprintln!("{name}: resolved={resolved}");
    }
}
