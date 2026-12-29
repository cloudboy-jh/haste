use super::*;

async fn format_offline(raw: &str, edges: Edges, settings: &Settings) -> String {
    let mut report = crate::storage::events::Report::default();
    let text = prepare(raw, edges, settings, &mut report).await;
    assert_eq!(report.model_calls, 0);
    text
}

fn settings(mode: &str, words: &[&str]) -> Settings {
    Settings {
        dictation_mode: mode.into(),
        vocabulary: words.iter().map(|word| (*word).to_owned()).collect(),
        local_model: String::new(),
        ..Settings::default()
    }
}

#[tokio::test]
async fn raw_preserves_speech_even_in_the_middle_of_a_word() {
    let raw = "  open ai  comma\nnew line. ";
    let options = settings("raw", &["open ai=OpenAI"]);
    assert_eq!(
        format_offline(raw, (Some('x'), Some('y')), &options).await,
        raw
    );
}

#[tokio::test]
async fn longest_whole_phrase_wins_once_and_preserves_punctuation() {
    let options = settings(
        "smart",
        &[
            "open=launch",
            "Open AI=OpenAI",
            "OpenAI=other",
            "Rust",
            "C++",
            "École",
            "token=new line",
        ],
    );
    assert_eq!(
        format_offline(
            "OPEN   ai, open rust, rusty rust_lib c++ école token.",
            (None, None),
            &options
        )
        .await,
        "OpenAI, launch Rust, rusty rust_lib C++ École new line."
    );
}

#[tokio::test]
async fn smart_respects_breaks_and_does_not_double_transcriber_punctuation() {
    let options = settings("smart", &[]);
    assert_eq!(
        format_offline(
            "One, comma  two question mark. New paragraph. 3.14   ( yes ) new line end",
            (None, None),
            &options
        )
        .await,
        "One, two?\n\n3.14 (yes)\nend"
    );
    assert_eq!(
        format_offline("new line", (Some('a'), Some('b')), &options).await,
        "\n"
    );
}

#[tokio::test]
async fn selection_edges_are_not_part_of_the_transcript() {
    let options = settings("smart", &[]);
    for (left, right, raw, expected) in [
        (Some('x'), Some('y'), "next", " next "),
        (Some(' '), Some(' '), "next", "next"),
        (Some('('), Some(')'), "next", "next"),
        (Some('x'), Some('.'), "next.", " next"),
        (Some('\n'), Some(','), "next.", "next"),
        (Some('x'), Some('y'), "comma", ", "),
        (Some('/'), Some('/'), "path", "path"),
        (Some('x'), Some('?'), "question mark", ""),
    ] {
        assert_eq!(format_offline(raw, (left, right), &options).await, expected);
    }
}

#[tokio::test]
async fn offline_polish_does_not_recase_a_term_or_finish_a_fragment() {
    let options = settings("polished", &["iphone=iPhone"]);
    assert_eq!(
        format_offline("um, iphone works. uh, try again", (None, None), &options).await,
        "iPhone works. Try again."
    );
    assert_eq!(
        format_offline("uh, try", (Some(' '), Some('a')), &options).await,
        "try "
    );
}

#[tokio::test]
async fn malformed_terms_cannot_erase_or_inject_control_characters() {
    let options = settings(
        "smart",
        &["=start", "safe=", "word=two=three", "test=abc\0"],
    );
    assert_eq!(
        format_offline("safe word test", (None, None), &options).await,
        "safe word test"
    );
    assert!(!valid_text("truncated\0speech"));
}

#[tokio::test]
async fn developer_phrases_are_bounded_and_personal_spelling_wins() {
    let options = settings("smart", &["git hub=GHE"]);
    assert_eq!(
        format_offline(
            "git hub comma v s code and type script use the a p i",
            (None, None),
            &options,
        )
        .await,
        "GHE, VS Code and TypeScript use the API"
    );
    assert_eq!(
        format_offline(
            "api_key apiary https://github.com/period api.json --comma",
            (None, None),
            &options,
        )
        .await,
        "api_key apiary https://github.com/period api.json --comma"
    );
    let polished = settings("polished", &[]);
    assert_eq!(
        format_offline("n p m", (None, None), &polished).await,
        "npm."
    );
}

#[tokio::test]
async fn a_dictated_command_keeps_case_spacing_and_arguments() {
    for mode in ["smart", "polished"] {
        let options = settings(mode, &["status=state"]);
        for text in [
            "git status --short",
            "cargo test  -- api",
            "npm run build",
            "curl https://example.org/period",
            r#".\tool.exe --name "new line""#,
        ] {
            assert_eq!(format_offline(text, (None, None), &options).await, text);
        }
    }
}

#[tokio::test]
async fn short_spoken_punctuation_does_not_echo_asr_marks() {
    let options = settings("smart", &[]);
    for (raw, expected) in [
        ("Really? question mark.", "Really?"),
        ("yes! exclamation point.", "yes!"),
        ("open paren hello close paren semi colon", "(hello);"),
        ("wait, ellipsis.", "wait..."),
        ("c plus plus comma c sharp", "C++, C#"),
    ] {
        assert_eq!(format_offline(raw, (None, None), &options).await, expected);
    }
}
