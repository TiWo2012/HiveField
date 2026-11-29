use super::config::*;
use super::helpers::*;
use super::server::*;

#[test]
fn percent_decoding_handles_escapes() {
    assert_eq!(percent_decode("hello%20world"), "hello world");
    assert_eq!(percent_decode("a+b"), "a b");
    assert_eq!(percent_decode("%2Ftmp"), "/tmp");
    assert_eq!(percent_decode("100%"), "100%");
}

#[test]
fn query_parsing_splits_pairs() {
    let q = parse_query("offset=12&strip=1&path=%2Ftmp");
    assert_eq!(q.get("offset").map(String::as_str), Some("12"));
    assert_eq!(q.get("strip").map(String::as_str), Some("1"));
    assert_eq!(q.get("path").map(String::as_str), Some("/tmp"));
}

#[test]
fn ansi_stripping_keeps_plain_text() {
    assert_eq!(strip_ansi("\x1b[31mred\x1b[0m text"), "red text");
    assert_eq!(strip_ansi("\x1b]0;title\x07done"), "done");
    assert_eq!(strip_ansi("\x1b[2K\rprogress 10%"), "\rprogress 10%");
    assert_eq!(strip_ansi("plain"), "plain");
}

#[test]
fn named_keys_map_to_terminal_sequences() {
    assert_eq!(key_sequence("Enter"), Some("\r"));
    assert_eq!(key_sequence("Ctrl+C"), Some("\x03"));
    assert_eq!(key_sequence("up"), Some("\x1b[A"));
    assert_eq!(key_sequence("nonsense"), None);
}

#[test]
fn tokens_are_32_hex_chars_and_unique() {
    let a = random_token();
    let b = random_token();
    assert_eq!(a.len(), 32);
    assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}
