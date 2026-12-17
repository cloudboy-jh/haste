use super::*;
use std::fs;
use std::path::{Path, PathBuf};

fn commands(steps: &[&str]) -> Vec<String> {
    steps.iter().map(|s| (*s).to_owned()).collect()
}

fn workspace() -> Skill {
    Skill::new(
        "Work Day",
        commands(&["Open Notepad", "Open {count} new tabs in Brave"]),
    )
    .unwrap()
}

fn expand_one(skill: Skill, text: &str) -> Result<Option<Vec<String>>> {
    Book {
        skills: vec![skill],
        ..Book::default()
    }
    .expand(text)
}

#[test]
fn counts_change_only_the_quantity_and_unknown_planner_requests_pass_through() {
    for (request, n) in [
        ("work day", 1),
        ("skill Work DAY three", 3),
        ("work day 20", 20),
    ] {
        let steps = expand_one(workspace(), request).unwrap().unwrap();
        assert_eq!(steps[0], "Open Notepad");
        assert_eq!(single_call(&steps[1]).unwrap().1["count"], n);
    }
    for tail in [
        "0",
        "21",
        "-1",
        "+2",
        "1.5",
        "two then open Notepad",
        "2; quit",
        "99999999",
    ] {
        assert!(expand_one(workspace(), &format!("work day {tail}")).is_err());
    }
    assert!(expand_one(workspace(), "skill does not exist").is_err());
    assert!(expand_one(workspace(), "my tests").unwrap().is_none());
    assert!(expand_one(workspace(), "work daydream").unwrap().is_none());
}

#[test]
fn reject_unsafe_steps_as_a_unit_at_teaching_and_replay() {
    for step in [
        "run Work Day",
        "cmd /c calc",
        "write secret to clipboard",
        "read clipboard",
        "open https://example.com/a-private-path",
        "open https://example.com/?token=private",
        "open https://example.com/private/..",
        "open https://example.com/#secret",
        "open {count}.example.com",
        "open {count}{count} tabs in Brave",
        "open {n} tabs in Brave",
        "switch to tab {count} in Brave",
        "open Notepad then open Chrome",
    ] {
        let steps = commands(&["open Notepad", step]);
        assert!(Skill::new("unsafe", steps.clone()).is_err(), "{step}");
        let injected = Skill {
            name: "unsafe".into(),
            commands: steps,
        };
        assert!(expand_one(injected, "unsafe").is_err(), "{step}");
    }
    assert!(Skill::new("empty", Vec::new()).is_err());
    assert!(Skill::new("long", vec!["open Notepad".into(); MAX_STEPS + 1]).is_err());
    assert!(Skill::new("bad; name", commands(&["open Notepad"])).is_err());
}

#[test]
fn learning_uses_equivalent_calls_not_transcripts_and_requires_explicit_promotion() {
    let first = commands(&[
        "Please open Notepad.",
        "Start three new tabs in Brave Browser",
    ]);
    let second = commands(&["launch notepad", "open 3 new tabs in Brave"]);
    let a = learning::sequence(&first).unwrap();
    let b = learning::sequence(&second).unwrap();
    assert_eq!(a, b);
    let mut book = Book::default();
    book.record(a, 10);
    assert!(book.suggestions().is_empty());
    book.record(b, 20);
    let proposals = book.suggestions();
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].1, 2);
    assert!(book.skills.is_empty());
    assert!(!serde_json::to_string(&book).unwrap().contains("Please"));
    book.teach(Skill::new("Office", proposals[0].0.clone()).unwrap())
        .unwrap();
    assert!(book.suggestions().is_empty());
    assert_eq!(book.expand("office").unwrap().unwrap(), proposals[0].0);
}

#[test]
fn teaching_a_template_consumes_matching_proposals_but_not_different_targets() {
    let brave =
        learning::sequence(&commands(&["open Notepad", "open 3 new tabs in Brave"])).unwrap();
    let chrome =
        learning::sequence(&commands(&["open Notepad", "open 3 new tabs in Chrome"])).unwrap();
    let mut book = Book::default();
    book.record(brave.clone(), 10);
    book.teach(workspace()).unwrap();
    assert!(book.observations.is_empty());
    assert!(!book.record(brave, 20));
    assert!(book.record(chrome, 30));
}

#[test]
fn no_learning_even_of_partial_sequences_with_private_operands() {
    for private in [
        "open https://private.example.com",
        "open https://example.com/path?key=private",
        "write private to clipboard",
        "type private",
        "click private",
        "run Work Day",
        "unsupported",
    ] {
        assert!(learning::sequence(&commands(&["open Notepad", private, "open Chrome"])).is_none());
    }
}

#[test]
fn retention_ages_each_verification_even_when_the_same_workflow_recurs() {
    const DAY: u64 = 86_400_000;
    let mut book = Book::default();
    let steps = commands(&["open notepad", "open chrome"]);
    for time in [10, DAY, DAY + 20] {
        book.record(steps.clone(), time);
    }
    assert!(book.expire(DAY + 10, 0));
    assert_eq!(book.observations[0].times, [DAY]);
    assert!(book.suggestions().is_empty());
    assert!(book.expire(DAY * 2, 1));
    assert!(book.observations.is_empty());
    for i in 0..=learning::MAX_SIGHTINGS {
        book.record(steps.clone(), i as u64);
    }
    assert_eq!(book.observations[0].times[0], 1);
}

struct TestDir(PathBuf);
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn persist(dir: &Path, skill: Skill) -> Result<()> {
    store::update(dir, |book| {
        book.teach(skill)?;
        Ok(((), true))
    })
}

#[test]
fn persistence_replaces_case_insensitively_and_never_overwrites_bad_data() {
    let dir =
        TestDir(std::env::temp_dir().join(format!("haste-skills-{}", getrandom::u64().unwrap())));
    persist(&dir.0, workspace()).unwrap();
    persist(
        &dir.0,
        Skill::new(" work   day ", commands(&["open Chrome"])).unwrap(),
    )
    .unwrap();
    let saved = store::read(&dir.0).unwrap();
    assert_eq!(saved.skills.len(), 1);
    assert_eq!(saved.expand("work day").unwrap().unwrap(), ["open Chrome"]);
    let path = dir.0.join("skills.json");
    fs::write(&path, b"{broken").unwrap();
    assert!(persist(&dir.0, workspace()).is_err());
    assert_eq!(fs::read(path).unwrap(), b"{broken");
}
