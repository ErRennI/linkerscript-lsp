use std::path::Path;
use syntax::parse;

const FILES: &[&str] = &[
    "stm32f4.ld",
    "zephyr_like.ld",
    "linux_vmlinux_like.lds",
    "gnu_ld_default_x86_64.x",
    "riscv_baremetal.ld",
    "avr.x",
    "cortex_m_rt_link.x",
    "cortex_m_memory.x",
    "riscv_rt_link.x",
];

fn read(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/corpus")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn corpus_has_no_errors() {
    for f in FILES {
        let text = read(f);
        let p = parse(&text);
        assert!(p.errors().is_empty(), "{f}: {:#?}", p.errors());
    }
}

#[test]
fn corpus_is_lossless() {
    for f in FILES {
        let text = read(f);
        assert_eq!(parse(&text).syntax_node().text().to_string(), text, "{f}");
    }
}

#[test]
fn corpus_files_have_reasonable_size() {
    for f in FILES {
        let lines = read(f).lines().count();
        assert!((20..=200).contains(&lines), "{f}: {lines} lines");
    }
}
