//! Large linker scripts for the benchmarks and the performance tests.
//!
//! Shared code, not a test of its own: `tests/perf.rs` declares it as a
//! module, and the benchmarks of `analysis` and `syntax` include it with
//! `#[path]`, so it uses only `std`.

/// The file names and texts of an include chain of `len` files, read
/// inside `SECTIONS`: `chain_00.ld` includes `chain_01.ld`, which includes
/// `chain_02.ld`, and so on. Each defines an output section and symbols,
/// and uses symbols that [`generate_large_script`] defines, so the chain
/// is meant to be loaded next to such a script.
pub fn generate_include_chain(len: usize) -> Vec<(String, String)> {
    (0..len)
        .map(|i| {
            let mut text = format!(
                "/* Part {i} of the include chain, read inside SECTIONS. */\n\
                 .chain{i} :\n\
                 {{\n\
                 \x20   __chain{i}_start = .;\n\
                 \x20   *(.chain{i} .chain{i}.*)\n\
                 \x20   __chain{i}_end = .;\n\
                 }} >FLASH\n\
                 __chain{i}_size = SIZEOF(.chain{i}) + __s0_size;\n"
            );
            if i + 1 < len {
                text.push_str(&format!("INCLUDE {}\n", chain_file_name(i + 1)));
            }
            (chain_file_name(i), text)
        })
        .collect()
}

/// The name of file `i` of [`generate_include_chain`].
pub fn chain_file_name(i: usize) -> String {
    format!("chain_{i:02}.ld")
}

/// A linker script of about `lines` lines (at least about 40): a `MEMORY`
/// block, output sections with input sections, symbol assignments in and
/// between them, `PROVIDE`s and an `ASSERT`, and an `INCLUDE` of the first
/// file of [`generate_include_chain`] inside `SECTIONS`. With the files of
/// the chain loaded next to it, neither it nor they have diagnostics.
///
/// Expressions stay shallow, well under the parser's nesting limit.
pub fn generate_large_script(lines: usize) -> String {
    let mut out = String::from(
        "/* Generated for benchmarks: memory, many output sections, symbols. */\n\
         ENTRY(Reset_Handler)\n\
         \n\
         MEMORY\n\
         {\n\
         \x20   FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 2048K\n\
         \x20   RAM (rwx) : ORIGIN = 0x20000000, LENGTH = 512K\n\
         \x20   CCMRAM (rw) : ORIGIN = 0x10000000, LENGTH = 64K\n\
         }\n\
         \n\
         _estack = ORIGIN(RAM) + LENGTH(RAM);\n\
         _min_heap_size = 0x200;\n\
         _min_stack_size = 0x400;\n\
         \n\
         SECTIONS\n\
         {\n",
    );
    out.push_str(&format!("    INCLUDE {}\n\n", chain_file_name(0)));
    let mut count = out.lines().count();
    // The footer below takes 3 lines.
    let mut i = 0;
    while i == 0 || count + SECTION_LINES + 3 <= lines {
        push_section(&mut out, i);
        count += SECTION_LINES;
        i += 1;
    }
    let last = i - 1;
    out.push_str(&format!(
        "}}\n\
         \n\
         ASSERT(__s{last}_end >= __s0_start, \"output sections out of order\");\n"
    ));
    out
}

/// The lines that [`push_section`] appends.
const SECTION_LINES: usize = 12;

/// Appends output section `i` and assignments after it.
fn push_section(out: &mut String, i: usize) {
    let (place, kind) = match i % 3 {
        0 => (">FLASH", "text"),
        1 => (">RAM AT>FLASH", "data"),
        _ => (">CCMRAM", "bss"),
    };
    out.push_str(&format!(
        "    .s{i} :\n\
         \x20   {{\n\
         \x20       . = ALIGN(4);\n\
         \x20       __s{i}_start = .;\n\
         \x20       *(.{kind}.s{i})\n\
         \x20       *(.{kind}.s{i}.*)\n\
         \x20       KEEP(*(SORT(.{kind}.s{i}.keep.*)))\n\
         \x20       PROVIDE(__s{i}_weak = __s{i}_start);\n\
         \x20       __s{i}_end = .;\n\
         \x20   }} {place}\n\
         \x20   __s{i}_size = __s{i}_end - __s{i}_start;\n\
         \x20   __s{i}_load = LOADADDR(.s{i}) + SIZEOF(.s{i});\n"
    ));
}

/// `x = ((...(1)...));` with `depth` levels of parentheses, as deep as the
/// parser takes (5 000) when `depth` is near that.
pub fn deep_parens(depth: usize) -> String {
    format!("x = {}1{};\n", "(".repeat(depth), ")".repeat(depth))
}

/// `x = a0 ? 0 : a1 ? 1 : ... : 0;`, a `?:` chain of `links` links whose
/// conditions are symbols that no script defines.
pub fn ternary_chain(links: usize) -> String {
    let mut out = String::from("x = ");
    for i in 0..links {
        out.push_str(&format!("a{i} ? {i} : "));
    }
    out.push_str("0;\n");
    out
}

/// `x = DEFINED(c0) ? c0 : DEFINED(c1) ? c1 : ... : 0;`, a chain of
/// `links` uses of symbols that no script defines, each guarded by
/// `DEFINED`, which exempts it from the undefined-symbol warning.
pub fn defined_chain(links: usize) -> String {
    let mut out = String::from("x = ");
    for i in 0..links {
        out.push_str(&format!("DEFINED(c{i}) ? c{i} : "));
    }
    out.push_str("0;\n");
    out
}

/// `x = DEFINED(c0) ? c1 : DEFINED(c1) ? c2 : ... : 0;`, a chain of `links`
/// uses of symbols that no script defines, each guarded by the `DEFINED`
/// of another name, which exempts none of them: each gets a warning.
pub fn crossed_defined_chain(links: usize) -> String {
    let mut out = String::from("x = ");
    for i in 0..links {
        out.push_str(&format!("DEFINED(c{i}) ? c{} : ", i + 1));
    }
    out.push_str("0;\n");
    out
}

/// `x = a0 ? 0 @ : a1 ? 1 @ : ... : 0;`, the `?:` chain of
/// [`ternary_chain`] with a character that starts no token in each link,
/// which ld skips with a warning.
pub fn invalid_char_chain(links: usize) -> String {
    let mut out = String::from("x = ");
    for i in 0..links {
        out.push_str(&format!("a{i} ? {i} @ : "));
    }
    out.push_str("0;\n");
    out
}

/// `x = 1+1+...+1;` with `terms` terms.
pub fn plus_chain(terms: usize) -> String {
    let mut out = String::from("x = 1");
    for _ in 1..terms {
        out.push_str("+1");
    }
    out.push_str(";\n");
    out
}

/// `stm32f4.ld` of the syntax crate's corpus: a typical vendor script.
pub const STM32F4: &str = include_str!("../../../syntax/tests/corpus/stm32f4.ld");
/// `link.x` of a Cortex-M runtime, from the syntax crate's corpus; it
/// includes `memory.x` ([`CORTEX_M_MEMORY`]) and `device.x`.
pub const CORTEX_M_RT_LINK: &str = include_str!("../../../syntax/tests/corpus/cortex_m_rt_link.x");
/// A `memory.x` for [`CORTEX_M_RT_LINK`].
pub const CORTEX_M_MEMORY: &str = include_str!("../../../syntax/tests/corpus/cortex_m_memory.x");

/// A character typed in an expression: the text of a file before and after
/// it, each with the byte offset of the cursor (after the character, in
/// the text after it).
pub struct TypingEdit {
    pub path: &'static str,
    pub texts: [(String, usize); 2],
}

impl TypingEdit {
    /// `typed` inserted after the first `anchor` in `text`.
    fn new(path: &'static str, text: &str, anchor: &str, typed: char) -> TypingEdit {
        let at = text.find(anchor).expect("anchor in text") + anchor.len();
        let mut edited = text.to_string();
        edited.insert(at, typed);
        TypingEdit {
            path,
            texts: [(text.to_string(), at), (edited, at + typed.len_utf8())],
        }
    }
}

/// A character typed at the end of a symbol in an expression of
/// [`STM32F4`], as `/bench/stm32f4.ld`.
pub fn stm32f4_edit() -> TypingEdit {
    TypingEdit::new("/bench/stm32f4.ld", STM32F4, ". = . + _Min_Stack_Size", 's')
}

/// A character typed at the end of a symbol in an expression of
/// [`CORTEX_M_RT_LINK`], as `/bench/link.x`; [`CORTEX_M_MEMORY`] goes in
/// `/bench/memory.x`.
pub fn cortex_m_rt_edit() -> TypingEdit {
    TypingEdit::new(
        "/bench/link.x",
        CORTEX_M_RT_LINK,
        "PROVIDE(_stack_start = _ram_end",
        's',
    )
}
