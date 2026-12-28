//! Inlay hints.

use crate::inlay_hints;
use crate::test_utils::fixture;

/// Each hint as the text before it and its label.
fn hints(text: &str) -> Vec<(String, String)> {
    let (an, file, _) = fixture(text);
    inlay_hints(&an, file)
        .into_iter()
        .map(|h| {
            let end = usize::from(h.offset);
            (an.file_text(file)[..end].to_string(), h.label)
        })
        .collect()
}

#[test]
fn inlay_region_end() {
    let text = "MEMORY {\n  RAM : ORIGIN = 0x20000000, LENGTH = 128K\n  FLASH : ORIGIN = 0x08000000, LENGTH = 1M\n}\n";
    let hints = hints(text);
    assert_eq!(hints.len(), 2);
    assert!(hints[0].0.ends_with("LENGTH = 128K"), "{:?}", hints[0]);
    assert_eq!(hints[0].1, "→ end 0x20020000");
    assert!(hints[1].0.ends_with("LENGTH = 1M"), "{:?}", hints[1]);
    assert_eq!(hints[1].1, "→ end 0x8100000");
}

#[test]
fn inlay_skips_unevaluable_regions() {
    let text = "MEMORY {\n  A : ORIGIN = foo, LENGTH = 1K\n  B : ORIGIN = 0, LENGTH = 1K\n}\n";
    let hints = hints(text);
    assert_eq!(hints.len(), 1);
    assert_eq!(hints[0].1, "→ end 0x400");
}

#[test]
fn inlay_only_requested_file() {
    use crate::test_utils::multi_fixture;
    let (an, main) = multi_fixture(
        "//- /main.ld\nMEMORY {\n  INCLUDE inc.ld\n  A : ORIGIN = 0, LENGTH = 1K\n}\n//- /inc.ld\nB : ORIGIN = 0x100, LENGTH = 1K\n",
    );
    let main_hints = inlay_hints(&an, main);
    assert_eq!(main_hints.len(), 1);
    assert_eq!(main_hints[0].label, "→ end 0x400");
}

#[test]
fn inlay_keeps_hints_for_duplicate_region_names() {
    let text = "MEMORY {\n  RAM : ORIGIN = 0x1000, LENGTH = 0x400\n  RAM : ORIGIN = 0x2000, LENGTH = 0x800\n}\n";
    let hints = hints(text);
    assert_eq!(hints.len(), 2);
    assert_eq!(hints[0].1, "→ end 0x1400");
    assert_eq!(hints[1].1, "→ end 0x2800");
}
