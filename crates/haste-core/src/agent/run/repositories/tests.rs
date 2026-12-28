use super::*;

fn repos(names: &[&str]) -> Vec<Checkout> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| Checkout {
            name: (*name).into(),
            id: i.to_string(),
        })
        .collect()
}

#[test]
fn spoken_count_never_becomes_first_n_or_all_by_accident() {
    let text = "Use Oh My Pi to update sign-in across all three repos on BruisedPear.";
    assert!(matches(text));
    let parsed = request::parse(text).unwrap();
    assert_eq!(parsed.agent, Some(Agent::Omp));
    assert_eq!(parsed.task, "update sign-in");
    assert_eq!(parsed.host.as_deref(), Some("bruisedpear"));
    assert!(parsed.select(repos(&["web", "api"])).is_err());
    assert!(parsed
        .select(repos(&["web", "api", "ios", "demo"]))
        .is_err());
    assert_eq!(
        parsed.select(repos(&["web", "ios", "api"])).unwrap()[0].name,
        "api"
    );
}

#[test]
fn explicit_names_must_resolve_once_and_in_request_order() {
    let text = "Please use Claude Code to fix the login form in repos web-app, API and iOS.";
    let parsed = request::parse(text).unwrap();
    assert_eq!(parsed.agent, Some(Agent::Claude));
    let selected = parsed
        .select(repos(&["api", "other", "web_app", "iOS"]))
        .unwrap();
    let names: Vec<_> = selected.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["web_app", "api", "iOS"]);
    assert!(parsed.select(repos(&["api", "ios"])).is_err());
    assert!(parsed
        .select(repos(&["web-app", "api", "ios", "webApp"]))
        .is_err());
}

#[cfg(unix)]
#[test]
fn routing_does_not_lowercase_or_send_the_root_to_the_agent() {
    let parsed = request::parse(
        "Use OMP to fix Sign In across all repos under /Users/François/My Code on this Mac",
    )
    .unwrap();
    assert_eq!(parsed.task, "fix Sign In");
    assert_eq!(parsed.root.as_deref(), Some("/Users/François/My Code"));
    assert_eq!(parsed.host.as_deref(), Some("this mac"));
}

#[test]
fn bad_dispatch_is_not_a_planner_fallback() {
    for text in [
        "Use OMP to fix login across repos web and web",
        "Use Oh My Pi to fix login across all nine repos",
        "Use Oh My Pi to fix login across all repos on -oProxyCommand=oops",
        "Use Claude Code to fix login across repos web and ../api",
        "Use Codex to fix login across all repos",
        "Use OMP to push changes across repos web and api",
        "Use OMP to fix login across all repos under relative/path",
        "Use OMP to fix /private/example across all repos",
        "Use OMP to use token sk-private across all repos",
    ] {
        assert!(matches(text), "{text}");
        assert!(request::parse(text).is_err(), "{text}");
    }
    assert!(!matches("Open the Haste repo on GitHub"));
    assert!(!matches("Open the OMP repo on GitHub"));
    assert!(!matches("Use this computer to play music"));
    assert!(!matches("Install Oh My Pi"));
}

#[test]
fn aliases_and_executable_exclusions_apply_together() {
    let mut settings = Settings::default();
    settings
        .excluded_apps
        .extend(["omp.exe".into(), "Claude Code".into()]);
    assert!(!Agent::Omp.permitted(&settings));
    assert!(!Agent::Claude.permitted(&settings));
    assert!(!label("../../secret"));
    assert!(!label("api\nAccept all"));
    assert!(!label("api\u{202e}ab"));
}

#[tokio::test]
async fn changing_one_agent_and_accepting_the_rest_preserves_declines() {
    let text = "Use OMP to fix sign-in across all four repos";
    let request = request::parse(text).unwrap();
    let repos = repos(&["api", "docs", "ios", "web"]);
    let (_steer, steer) = mpsc::unbounded_channel();
    let (events, mut incoming) = mpsc::unbounded_channel();
    let mut run = AgentRun::new(
        None,
        Arc::new(ToolRegistry::empty()),
        Arc::new(crate::safety::DefaultGate::new()),
        Arc::new(crate::overlay::ConsoleOverlay::new(false)),
        RunConfig::default(),
        text.into(),
        WindowContext::unknown(),
        RunChannels {
            steer,
            events,
            cancel: Default::default(),
        },
    );
    let respond = async {
        for answer in [
            "Change agent",
            "Claude Code",
            "Accept",
            "Decline",
            "Accept all",
        ] {
            let Some(RunEvent::Choice {
                prompt,
                options,
                share,
                respond,
            }) = incoming.recv().await
            else {
                panic!("Expected a review choice")
            };
            assert!(!share);
            if answer == "Accept" {
                assert!(prompt.contains("Claude Code"));
                assert!(!options.iter().any(|s| s == "Accept all"));
            }
            if answer == "Accept all" {
                assert!(prompt.contains("ios, web"));
                assert!(!prompt.contains("docs"));
            }
            respond
                .send(options.iter().position(|s| s == answer).unwrap())
                .unwrap();
        }
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(
            review(
                &mut run,
                &request,
                &Destination::Local,
                &repos,
                &AGENTS,
                false
            ),
            respond
        )
    })
    .await
    .unwrap();
    assert_eq!(
        result.unwrap(),
        [
            Some(Agent::Claude),
            None,
            Some(Agent::Omp),
            Some(Agent::Omp)
        ]
    );
}

// Exercise the real source boundary and git --no-index checks, without calling
// a provider or accessing an installed user's project, agents or SSH settings.
#[cfg(unix)]
#[test]
fn worker_rejects_path_edits_ambiguous_snippets_and_concurrent_changes() {
    let spec = concat!(
        "__name__ = 'spec'\n",
        include_str!("worker.py"),
        r#"
context = [{'file': 0, 'name': 'main.rs', 'source': 'one one\ntwo\n'}]
for edit in [{'file': '../out', 'old': 'two', 'new': 'three'},
             {'file': -1, 'old': 'two', 'new': 'three'},
             {'file': 0, 'old': 'one', 'new': 'three'},
             {'file': 0, 'old': 'two', 'new': 'three', 'path': '../out'}]:
    try:
        replacements({'edits': [edit]}, context)
        raise AssertionError('unsafe edit accepted')
    except Blocked:
        pass
changes = replacements({'edits': [{'file': 0, 'old': 'two', 'new': 'three\nfour'}]}, context)
with tempfile.TemporaryDirectory() as tmp:
    cwd = Path(tmp).resolve()
    assert stats({'git': '/usr/bin/git'}, cwd, changes) == {'files': 1, 'added': 2, 'removed': 1}
    path = cwd / 'main.rs'
    path.write_bytes(b'user edit')
    try:
        apply(cwd, changes)
        raise AssertionError('stale write accepted')
    except Blocked:
        assert path.read_bytes() == b'user edit'
    path.write_bytes(changes['main.rs'][0])
    os.link(path, cwd / 'alias')
    try:
        apply(cwd, changes)
        raise AssertionError('hard link accepted')
    except Blocked:
        assert path.read_bytes() == changes['main.rs'][0]
    (cwd / 'alias').unlink()
    apply(cwd, changes)
    assert path.read_text() == 'one one\nthree\nfour\n'
"#
    );
    assert!(std::process::Command::new("/usr/bin/python3")
        .args(["-I", "-B", "-S", "-c", spec])
        .status()
        .unwrap()
        .success());
}
