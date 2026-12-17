use super::*;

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
    assert_eq!(prepare(raw, (Some('x'), Some('y')), &options).await, raw);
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
        prepare(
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
        prepare(
            "One, comma  two question mark. New paragraph. 3.14   ( yes ) new line end",
            (None, None),
            &options
        )
        .await,
        "One, two?\n\n3.14 (yes)\nend"
    );
    assert_eq!(
        prepare("new line", (Some('a'), Some('b')), &options).await,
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
        assert_eq!(prepare(raw, (left, right), &options).await, expected);
    }
}

#[tokio::test]
async fn offline_polish_does_not_recase_a_term_or_finish_a_fragment() {
    let options = settings("polished", &["iphone=iPhone"]);
    assert_eq!(
        prepare("um, iphone works. uh, try again", (None, None), &options).await,
        "iPhone works. Try again."
    );
    assert_eq!(
        prepare("uh, try", (Some(' '), Some('a')), &options).await,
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
        prepare("safe word test", (None, None), &options).await,
        "safe word test"
    );
    assert!(!valid_text("truncated\0speech"));
}
