//! Hostile and degenerate files through the public entry points (todo.md T7.2): nothing panics,
//! every read and render stays within the caps, and a bad file is an error, not a crash.

use md_view::bridge::parse_message;
use md_view::documents::MAX_TEXT_BYTES;
use md_view::markdown_render::render_markdown;
use md_view::viewer::document_parts;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Generous enough for a debug build on a slow machine; catches quadratic blow-ups, not jitter.
const SLOW: Duration = Duration::from_secs(20);

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn parts_in_time(path: &Path) -> md_view::viewer::DocParts {
    let start = Instant::now();
    let parts = document_parts(path, false).unwrap();
    assert!(
        start.elapsed() < SLOW,
        "{}: {:?}",
        path.display(),
        start.elapsed()
    );
    parts
}

#[test]
fn empty_files_of_every_kind_render() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.md", "a.mmd", "a.csv", "a.tsv", "a.txt", "a.json"] {
        let parts = parts_in_time(&write(dir.path(), name, b""));
        assert!(!parts.subtitle.contains("first"), "{name}");
    }
}

#[test]
fn invalid_utf8_and_binary_render_as_text() {
    let dir = tempfile::tempdir().unwrap();
    // Not UTF-8, and holding cp1252's unassigned bytes, so it falls through to Latin-1.
    let invalid = b"# T\xc3\x28tle \x81\x8d\x8f\x90\x9d\xff\n";
    let parts = parts_in_time(&write(dir.path(), "bad.md", invalid));
    assert!(parts.body.contains("<h1"), "{}", parts.body);
    // Every byte value, NULs included, repeated: a binary file renamed `.md`, `.csv`, `.txt`.
    let binary: Vec<u8> = (0..=255u8).cycle().take(256 * 1024).collect();
    for name in ["bin.md", "bin.csv", "bin.txt", "bin.mmd"] {
        parts_in_time(&write(dir.path(), name, &binary));
    }
}

#[test]
fn byte_order_marks_are_decoded_not_shown() {
    let dir = tempfile::tempdir().unwrap();
    let utf16 = |be: bool| {
        let mut bytes = if be {
            vec![0xfe, 0xff]
        } else {
            vec![0xff, 0xfe]
        };
        for unit in "# Title\n".encode_utf16() {
            bytes.extend(if be {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            });
        }
        bytes
    };
    for (name, bytes) in [
        ("utf8.md", b"\xef\xbb\xbf# Title\n".to_vec()),
        ("le.md", utf16(false)),
        ("be.md", utf16(true)),
    ] {
        let body = parts_in_time(&write(dir.path(), name, &bytes)).body;
        assert!(body.contains(r#"<h1 id="title">Title"#), "{name}: {body}");
        assert!(!body.contains('\u{feff}'), "{name}");
    }
    // Only a BOM, and a BOM followed by half a UTF-16 unit.
    for bytes in [&b"\xef\xbb\xbf"[..], b"\xff\xfe", b"\xfe\xff", b"\xff\xfe#"] {
        parts_in_time(&write(dir.path(), "bom.md", bytes));
    }
}

#[test]
fn a_huge_single_line_is_cut_at_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let line = vec![b'a'; 2 * MAX_TEXT_BYTES];
    for name in ["long.md", "long.txt", "long.csv"] {
        let parts = parts_in_time(&write(dir.path(), name, &line));
        assert!(
            parts.subtitle.contains("first 5 MB of 10 MB"),
            "{name}: {}",
            parts.subtitle
        );
        // The page holds at most the cap's worth of text, plus markup.
        assert!(
            parts.body.len() < 2 * MAX_TEXT_BYTES,
            "{name}: {}",
            parts.body.len()
        );
    }
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    const DEEP: usize = 10_000;
    // Nesting by indentation grows with the square of the depth: as deep as the read cap allows.
    let indented = |step: &str, line: &str| {
        let mut text = String::new();
        let mut depth = 0;
        while text.len() + step.len() * depth + line.len() <= MAX_TEXT_BYTES {
            text.push_str(&step.repeat(depth));
            text.push_str(line);
            depth += 1;
        }
        text
    };
    let cases = [
        ("quote", "> ".repeat(DEEP) + "x\n"),
        ("list", "- ".repeat(DEEP) + "x\n"),
        ("indented list", indented("  ", "- x\n")),
        ("html", "<div>".repeat(DEEP) + &"</div>".repeat(DEEP)),
        ("emphasis", "*".repeat(DEEP) + "x" + &"*".repeat(DEEP)),
        ("links", "[".repeat(DEEP) + "x" + &"](y)".repeat(DEEP)),
        ("admonitions", indented("    ", "!!! note\n")),
    ];
    for (name, text) in cases {
        // Run on a thread with a small stack, like the UI thread's worst case.
        let handle = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                let start = Instant::now();
                let html = render_markdown(&text);
                (start.elapsed(), html.len())
            })
            .unwrap();
        let (elapsed, _) = handle.join().unwrap_or_else(|_| panic!("{name} panicked"));
        assert!(elapsed < SLOW, "{name}: {elapsed:?}");
    }
}

#[test]
fn a_million_emphasis_markers_render_in_time() {
    for text in [
        "*".repeat(1_000_000),
        "_".repeat(1_000_000),
        "*a".repeat(500_000),
        "**a*".repeat(250_000),
        "`".repeat(1_000_000),
        "[a](".repeat(250_000),
        "<".repeat(1_000_000),
        "\t".repeat(1_000_000),
        "\t- x\n".repeat(200_000),
        "- a\n    - b\n\n    - c\n- d\n\n".repeat(50_000),
        "|a".repeat(500_000) + "\n" + &"|-".repeat(500_000),
    ] {
        let start = Instant::now();
        render_markdown(&text);
        assert!(
            start.elapsed() < SLOW,
            "{:?}: {:?}",
            &text[..8],
            start.elapsed()
        );
    }
}

#[test]
fn awkward_names_render_and_unreadable_paths_are_errors() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["é ü 漢字.md", "a b.md", "a#b.md", "a%20b.md", "a?b.csv"] {
        // `?` is not allowed in Windows file names.
        if std::fs::write(dir.path().join(name), "# x\n").is_ok() {
            parts_in_time(&dir.path().join(name));
        }
    }
    // A folder, a missing file and a file deleted after it was opened are read errors.
    assert!(document_parts(dir.path(), false).is_err());
    let gone = write(dir.path(), "gone.md", b"x");
    std::fs::remove_file(&gone).unwrap();
    assert!(document_parts(&gone, false).is_err());
    #[cfg(unix)]
    {
        let link = dir.path().join("dangling.md");
        std::os::unix::fs::symlink(dir.path().join("nowhere.md"), &link).unwrap();
        assert!(document_parts(&link, false).is_err());
    }
}

#[test]
fn malformed_ipc_messages_are_refused() {
    let deep = "[".repeat(100_000);
    let huge = format!(
        r#"{{"id":1,"key":"k","method":"m","args":["{}"]}}"#,
        "x".repeat(2 << 20)
    );
    for body in [
        "",
        "null",
        "{",
        "\u{0}",
        r#"{"id":-1,"key":"k","method":"m","args":[]}"#,
        r#"{"id":1,"key":"k","method":"m","args":[],"x":1}"#,
        r#"{"id":1,"key":"k","method":"m"}"#,
        deep.as_str(),
        huge.as_str(),
    ] {
        assert!(
            parse_message(body).is_none(),
            "{:?}",
            &body[..body.len().min(40)]
        );
    }
}

#[test]
fn a_long_abbreviation_title_used_many_times_stays_bounded() {
    // Each use repeats the title: 10 KB x 4,000 uses asked for 40 MB, and a 5 MB file for far
    // more. The uses are in separate paragraphs and admonition titles: one budget for them all.
    let uses = "AB\n\n!!! note \"AB\"\n    x\n\n".repeat(2000);
    let body = render_markdown(&format!("{uses}*[AB]: {}\n", "t".repeat(10_000)));
    assert!(body.len() < 10 << 20, "{} bytes", body.len());
    assert!(body.contains("<abbr title=\"ttt"));
    // Past the budget the words stay, unwrapped.
    assert_eq!(body.matches("AB").count(), 4000);
    assert!(body.contains("<p>AB</p>"));
}
