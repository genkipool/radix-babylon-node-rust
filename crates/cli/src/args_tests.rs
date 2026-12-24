use super::*;

fn read<'a>(words: &[&'a str]) -> Option<Args<'a>> {
    Args::read(words, &["from", "user"], &["yes", "json"])
}

#[test]
fn flags_and_other_words_are_told_apart_in_any_order() {
    let args = read(&["/f", "--yes", "--from=a=b", "g", "--user="]).expect("known words");
    assert_eq!(args.value("from"), Some("a=b"), "split at the first `=`");
    assert_eq!(args.value("user"), Some(""));
    assert_eq!(args.value("yes"), None);
    assert!(args.has("yes") && !args.has("json") && !args.has("from"));
    assert_eq!(args.rest, ["/f", "g"]);
    assert_eq!(read(&[]), Some(Args::default()));
}

#[test]
fn an_unknown_repeated_or_misshapen_flag_is_refused() {
    for words in [
        &["--from=a", "--from=a"][..],
        &["--yes", "--yes"],
        &["--colour=red"],
        &["--no"],
        &["--from"],
        &["--yes=1"],
        &["--"],
        &["--="],
    ] {
        assert_eq!(read(words), None, "{words:?}");
    }
}

#[test]
fn one_word_and_the_configuration_file_after_it() {
    let of = |words: &[&'static str]| read(words).and_then(|args| args.word_and_config());
    assert_eq!(of(&["a", "--yes"]), Some(("a", crate::DEFAULT_CONFIG)));
    assert_eq!(of(&["a", "--yes", "/f"]), Some(("a", "/f")));
    assert_eq!(of(&[]), None);
    assert_eq!(of(&["a", "/f", "b"]), None);
}
