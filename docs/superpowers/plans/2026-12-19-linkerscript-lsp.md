# Linker Script LSP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** GNU ld linker scriptleri için Rust ile yazılmış, hata toleranslı tam bir dil sunucusu (`linkerscript-lsp`) ve onu çalıştıran bir Zed eklentisi.

**Architecture:** `syntax` crate'i bağlama duyarlı lexer + olay tabanlı elle yazılmış ayrıştırıcı ile kayıpsız `rowan` CST üretir. `analysis` crate'i LSP'den bağımsız, bayt ofseti (`TextSize`) ile çalışan saf özellik fonksiyonları sunar. `lsp` crate'i `tower-lsp` üzerinden bunları UTF-16 LSP konumlarına çevirerek yayınlar.

**Tech Stack:** Rust stable (1.97), `rowan`, `tower-lsp`, `tokio`, `expect-test`, `zed_extension_api`.

**Spec:** `docs/superpowers/specs/2026-12-19-linkerscript-lsp-design.md`

## Global Constraints

- Kesin olmayan denetimler `Warning`, kesin olanlar `Error`; geçerli GNU ld scriptinde hiç `Error` üretilmez.
- Ayrıştırıcı hiçbir girdide panik yapmaz; her bayt bir token'a, her token CST'ye girer (`tree.text() == input`).
- Biçimlendirici yorumları korur; çıktısı yeniden ayrıştırıldığında aynı anlamsal yapıyı (yorumsuz token dizisi) verir. Girinti 4 boşluk.
- Tanımsız sembol kullanımı yalnızca `Warning`.
- Sunucu ikili adı: `linkerscript-lsp`. Zed eklentisi onu PATH'te arar.
- Dosya uzantıları: `ld`, `lds`, `x` (Zed'de ayrıca `*.ld.in` yok — YAGNI).
- Lisans: MIT.

## Review Focus

1. **Bağlama bağlı sözcükler:** `foo-bar.o`, `.text.*`, `*crt?.o` girdi bölümünde tek bir dosya/kalıp adıdır; ifadede `a-b` çıkarmadır. Beklenen: ikisi de doğru ayrıştırılır (Task 4, 5 testleri).
2. **Yarım yazılmış kod:** `.text : { *(.text` gibi kapanmamış blok ve dosya sonunda kapanmamış `/*`. Beklenen: hata bir kez raporlanır, outline ve tamamlama çalışmaya devam eder (Task 2, 9 testleri).
3. **INCLUDE döngüsü:** `a.ld` `b.ld`'yi, `b.ld` `a.ld`'yi içerir. Beklenen: sonsuz döngü yok, semboller bir kez görülür (Task 7 testi).
4. **Taşma ve sıfıra bölme:** `ORIGIN(R) + LENGTH(R)` 2^64'ü aşarsa ya da `x / 0` varsa değerlendirici `None` döner, panik olmaz (Task 8 testi).
5. **UTF-16 konumları:** Yorumda Türkçe/emoji karakterler varken sonraki satırlardaki konumlar doğru eşlenir (Task 14 testi).

---

## Dosya yapısı

```
Cargo.toml                         # workspace
crates/syntax/src/
  lib.rs          # pub use; parse()
  kind.rs         # SyntaxKind, LinkerScriptLang (rowan::Language)
  lexer.rs        # lex()
  parser.rs       # Parser altyapısı (events, marker, recovery)
  grammar/mod.rs  # script, komutlar
  grammar/expr.rs # ifadeler
  grammar/memory.rs, phdrs.rs, version.rs, sections.rs
  ast.rs          # tipli sarmalayıcılar
crates/syntax/tests/{parse.rs, corpus.rs, corpus/*.ld}
crates/analysis/src/
  lib.rs          # Analysis, FileId, FileRange
  model.rs        # anlamsal model (tanım/kullanım)
  workspace.rs    # dosyalar + INCLUDE grafiği
  eval.rs         # ifade değerlendirici
  docs.rs         # anahtar kelime/fonksiyon belge tablosu
  known_symbols.rs # cortex-m-rt / riscv-rt sembolleri
  diagnostics.rs, completion.rs, hover.rs, navigation.rs,
  symbols.rs, folding.rs, semantic_tokens.rs, format.rs,
  inlay.rs, signature.rs
crates/analysis/src/tests/ (her modül için)  + test_utils.rs ($0 imleç)
crates/lsp/src/{main.rs, server.rs, line_index.rs, convert.rs}
crates/lsp/tests/smoke.rs
zed-extension/{extension.toml, Cargo.toml, src/lib.rs,
  languages/linkerscript/{config.toml, highlights.scm, brackets.scm, outline.scm}}
LICENSE, README.md
```

---

### Task 1: Workspace iskeleti ve lexer

**Files:**
- Create: `Cargo.toml`, `crates/syntax/Cargo.toml`, `crates/syntax/src/{lib.rs,kind.rs,lexer.rs}`, `LICENSE`, `.gitignore`
- Test: `crates/syntax/src/lexer.rs` içinde `#[cfg(test)] mod tests`

**Interfaces:**
- Produces:
  - `#[repr(u16)] enum SyntaxKind` — token türleri: `WHITESPACE, COMMENT, IDENT, NUMBER, STRING, L_PAREN, R_PAREN, L_CURLY, R_CURLY, COMMA, SEMICOLON, COLON, QUESTION, EQ, PLUS_EQ, MINUS_EQ, STAR_EQ, SLASH_EQ, SHL_EQ, SHR_EQ, AMP_EQ, PIPE_EQ, CARET_EQ, PLUS, MINUS, STAR, SLASH, PERCENT, SHL, SHR, AMP, AMP2, PIPE, PIPE2, CARET, TILDE, BANG, EQ2, NEQ, LT, GT, LTEQ, GTEQ, ERROR, EOF` + Task 2–5'te eklenecek düğüm türleri. `impl From<SyntaxKind> for rowan::SyntaxKind`.
  - `enum LinkerScriptLang {}` (`rowan::Language`), `type SyntaxNode = rowan::SyntaxNode<LinkerScriptLang>`, `SyntaxToken`, `SyntaxElement`.
  - `struct Token { kind: SyntaxKind, len: TextSize }`, `fn lex(text: &str) -> Vec<Token>`.

Lexer kuralı (bağlamdan bağımsız, ince taneli): `IDENT` = `[A-Za-z_.$][A-Za-z0-9_.$]*` (anahtar kelimeler de IDENT — parser metne bakar); `NUMBER` = rakamla başlayan `[0-9A-Za-z_]*` (sonek/önek doğrulaması eval'de); `STRING` = `"..."`; `-`, `*`, `?`, `/` gibi karakterler ayrı token. Dosya adlarını birleştirme Task 5'te parser'da yapılır (bitişik, arada boşluk olmayan token'lar tek `FILE_PATTERN` düğümünde toplanır).

- [ ] **Step 1: Testleri yaz**

```rust
#[test] fn lex_roundtrip_lengths() { // toplam uzunluk == girdi uzunluğu
    let s = "MEMORY { FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K } /* ç */";
    assert_eq!(lex(s).iter().map(|t| u32::from(t.len)).sum::<u32>() as usize, s.len());
}
#[test] fn lex_kinds() {
    let k: Vec<_> = lex("a<<=0x10;").iter().map(|t| t.kind).collect();
    assert_eq!(k, [IDENT, SHL_EQ, NUMBER, SEMICOLON]);
}
#[test] fn lex_dot_ident() { assert_eq!(kinds(".text.*"), [IDENT, STAR]); }
#[test] fn lex_unterminated_comment() { assert_eq!(kinds("/* abc"), [COMMENT]); } // + hata Task 2'de
#[test] fn lex_unterminated_string() { assert_eq!(kinds("\"abc"), [STRING]); }
#[test] fn lex_garbage_is_error() { assert_eq!(kinds("@"), [ERROR]); }
#[test] fn lex_never_panics_on_utf8() { lex("é🙂\u{0}"); }
```

- [ ] **Step 2: `cargo test -p syntax` — derleme hatasıyla FAIL**
- [ ] **Step 3: `lex` ve `SyntaxKind`'i uygula**
- [ ] **Step 4: `cargo test -p syntax` — PASS**
- [ ] **Step 5: Commit** `git commit -m "syntax: workspace scaffold and lexer"`

---

### Task 2: Parser altyapısı ve üst düzey komutlar

**Files:**
- Create: `crates/syntax/src/{parser.rs,grammar/mod.rs}`, `crates/syntax/tests/parse.rs`
- Modify: `kind.rs` (düğüm türleri), `lib.rs`

**Interfaces:**
- Consumes: `lex`, `SyntaxKind`.
- Produces:
  - `struct Parse { green: rowan::GreenNode, errors: Vec<SyntaxError> }`, `impl Parse { fn syntax_node(&self) -> SyntaxNode; fn errors(&self) -> &[SyntaxError] }`
  - `struct SyntaxError { message: String, range: TextRange }`
  - `fn parse(text: &str) -> Parse`
  - Düğüm türleri: `SCRIPT, COMMAND, ARG_LIST, MEMORY_CMD, SECTIONS_CMD, PHDRS_CMD, VERSION_CMD, ASSIGNMENT, PROVIDE, ASSERT_CMD, INCLUDE_CMD, INSERT_CMD, REGION_ALIAS_CMD, ERROR_NODE, NAME`.
  - Test yardımcısı (`tests/parse.rs`): `fn debug_tree(text) -> String` (rowan `{:#?}` + hata listesi), `expect_test::expect_file!` snapshot'ları `tests/snapshots/*.txt`.

Parser: rust-analyzer tarzı `Event` (Start/Finish/Token/Error) + `Marker`; trivia (WHITESPACE/COMMENT) builder'da otomatik eklenir. `p.at_kw("MEMORY")` IDENT metnine bakar (büyük/küçük harf duyarlı, GNU ld gibi). Kurtarma: tanınmayan token `ERROR_NODE`'a sarılır; `{`/`}` dengesi korunur; kurtarma kümesi = üst düzey anahtar kelimeler + `}` + `;`. Kapanmamış `/*` ve `"` için lexer'dan gelen token'a hata eklenir.

Bu task'ta: `ENTRY, INCLUDE, INPUT, GROUP, AS_NEEDED, OUTPUT, SEARCH_DIR, STARTUP, OUTPUT_FORMAT, OUTPUT_ARCH, TARGET, REGION_ALIAS, EXTERN, FORCE_COMMON_ALLOCATION, INHIBIT_COMMON_ALLOCATION, FORCE_GROUP_ALLOCATION, INSERT AFTER|BEFORE, NOCROSSREFS, NOCROSSREFS_TO, LD_FEATURE, ASSERT` ve üst düzey atamalar (ifade kısmı Task 3'e kadar tek token kabul edebilir — Task 3 genişletir).

- [ ] **Step 1: Testler** — snapshot'lar: `entry.ld` (`ENTRY(Reset_Handler)`), `group.ld` (`GROUP(libc.a AS_NEEDED(libm.so))`), `region_alias.ld`, `insert.ld`; ve:

```rust
#[test] fn lossless() { for s in SAMPLES { assert_eq!(parse(s).syntax_node().text().to_string(), *s); } }
#[test] fn garbage_recovers() {
    let p = parse("@@@ ENTRY(main)");
    assert_eq!(p.errors().len(), 1);
    assert!(debug_tree("@@@ ENTRY(main)").contains("COMMAND"));
}
#[test] fn unterminated_comment_reports_once() { assert_eq!(parse("ENTRY(a) /* x").errors().len(), 1); }
#[test] fn never_panics_fuzz() { for s in ["(", ")", "{", "}", "=", "SECTIONS {", "MEMORY { A :", "\u{0}"] { parse(s); } }
```

- [ ] **Step 2: FAIL** — `cargo test -p syntax`
- [ ] **Step 3: Altyapıyı ve komutları uygula**
- [ ] **Step 4: PASS** — `UPDATE_EXPECT=1 cargo test -p syntax` ile snapshot'ları üret, elle gözden geçir, sonra `cargo test -p syntax`
- [ ] **Step 5: Commit** `syntax: parser infrastructure and top-level commands`

---

### Task 3: İfadeler

**Files:** Create `crates/syntax/src/grammar/expr.rs`; Test `tests/parse.rs`, snapshots.

**Interfaces:**
- Produces: `fn expr(p: &mut Parser)` (grammar içinde); düğümler `BIN_EXPR, PREFIX_EXPR, TERNARY_EXPR, PAREN_EXPR, CALL_EXPR, NAME_REF, LITERAL, DOT_EXPR` (`.` konum sayacı NAME_REF yerine DOT_EXPR).

Öncelik (yüksekten düşüğe, GNU ld = C): unary `- ! ~` ; `* / %` ; `+ -` ; `<< >>` ; `< <= > >=` ; `== !=` ; `&` ; `^` ; `|` ; `&&` ; `||` ; `?:` (sağ birleşimli). Pratt ayrıştırma. `CALL_EXPR`: `IDENT(` — argümanlar virgülle; `CONSTANT(MAXPAGESIZE)` ve `SIZEOF(.text)` argümanı NAME_REF (nokta ile başlayan IDENT dahil).

- [ ] **Step 1: Testler** — snapshot `expr_precedence.ld`: `x = 1 + 2 * 3 << 1 == 14 ? a : b;`, `y = ALIGN(., 8) - ADDR(.text);`, `z = -~!1;`, `w = (a);`. Ek:

```rust
#[test] fn binary_minus_in_expr() { assert!(debug_tree("a = b-c;").contains("BIN_EXPR")); }
#[test] fn missing_operand_recovers() { assert_eq!(parse("a = 1 + ;").errors().len(), 1); }
```

- [ ] **Step 2: FAIL** · **Step 3: Pratt ayrıştırıcıyı uygula; atamalar (`=`, `+=` … `^=`, `HIDDEN`, `PROVIDE`, `PROVIDE_HIDDEN`) bu ifadeyi kullanır** · **Step 4: PASS** · **Step 5: Commit** `syntax: expressions`

---

### Task 4: MEMORY, PHDRS, VERSION

**Files:** Create `grammar/{memory.rs,phdrs.rs,version.rs}`; snapshots.

**Interfaces:**
- Produces düğümler: `MEMORY_REGION` (çocuklar: `NAME`, `MEMORY_ATTRS`, `ORIGIN_SPEC`, `LENGTH_SPEC`), `PHDR` (`NAME`, tip IDENT/NUMBER, opsiyonel `FILEHDR`, `PHDRS`, `AT(expr)`, `FLAGS(expr)`), `VERSION_NODE` (`NAME`?, `VERSION_SCOPE` (`global:`/`local:` + `VERSION_PATTERN`ler, `extern "C++" {}`), bağımlılık NAME_REF'i).

MEMORY: `name [(attrs)] : (ORIGIN|org|o) = expr , (LENGTH|len|l) = expr`; virgül opsiyonel; attrs `[rwxailRWXAIL!]+`. Bölge adı IDENT; `INCLUDE` MEMORY içinde de geçerli.

- [ ] **Step 1: Testler** — snapshot'lar: `memory_stm32.ld` (`FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 512K` + `RAM (xrw) : org = 0x20000000, len = 128K`), `phdrs.ld` (`headers PT_PHDR PHDRS ; text PT_LOAD FILEHDR PHDRS ; dyn PT_DYNAMIC FLAGS(6);`), `version.ld` (`VERS_1.1 { global: foo1; local: old*; }; VERS_2.0 { extern "C++" { ns::*; }; } VERS_1.1;`). Ek: `#[test] fn memory_missing_length() { assert_eq!(parse("MEMORY { R : ORIGIN = 0 }").errors().len(), 1); }`
- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `syntax: MEMORY, PHDRS, VERSION`

---

### Task 5: SECTIONS (tam)

**Files:** Create `grammar/sections.rs`; snapshots.

**Interfaces:**
- Produces düğümler: `OUTPUT_SECTION` (`NAME`, `SECTION_ADDR`, `SECTION_TYPE` (`NOLOAD|DSECT|COPY|INFO|OVERLAY|READONLY|TYPE=expr`), `AT_LMA`, `ALIGN_SPEC`, `ALIGN_WITH_INPUT`, `SUBALIGN_SPEC`, `SECTION_CONSTRAINT`, `SECTION_BODY`, `REGION_REF` (`>`), `LMA_REGION_REF` (`AT>`), `PHDR_REF` (`:`), `FILL_EXPR` (`=`)), `INPUT_SECTION` (`FILE_PATTERN`, `INPUT_SECTION_FLAGS`, `EXCLUDE_FILE`, `SECTION_PATTERN_LIST` (`SORT_BY_NAME|SORT_BY_ALIGNMENT|SORT_BY_INIT_PRIORITY|SORT_NONE|SORT|REVERSE` iç içe)), `KEEP`, `DATA_CMD` (`BYTE|SHORT|LONG|QUAD|SQUAD`), `FILL_CMD`, `CREATE_OBJECT_SYMBOLS`, `CONSTRUCTORS`, `OVERLAY_CMD` (+ `OVERLAY_SECTION`), `COMMON`.

Çıktı bölümü adı: IDENT, `/DISCARD/` (SLASH IDENT SLASH bitişik), veya tırnaklı STRING. `FILE_PATTERN` / `SECTION_PATTERN`: bitişik token birleştirme — `IDENT|STAR|QUESTION|MINUS|L_BRACK..R_BRACK|COLON(archive:member)|NUMBER` token'ları arada trivia yokken tek düğümde toplanır. Bölüm gövdesinde bir ifadeyle bir dosya kalıbını ayırma: `IDENT` ardından `=`/`+=` vb. → atama; `IDENT(` ve IDENT bir bilinen komutsa → komut; aksi halde girdi bölümü.

- [ ] **Step 1: Testler** — snapshot'lar: `sections_cortexm.ld` (`.isr_vector`, `.text` ile `KEEP(*(.isr_vector))`, `*(.text*)`, `. = ALIGN(4); _etext = .;`, `.data : AT(_sidata) { ... } >RAM AT> FLASH`, `.bss (NOLOAD) : { *(COMMON) } >RAM`, `/DISCARD/ : { libc.a ( * ) }`), `sections_sort.ld` (`*(SORT_BY_NAME(SORT_BY_ALIGNMENT(.text.*)))`, `*(EXCLUDE_FILE(*crtend.o *otherfile.o) .ctors)`), `overlay.ld` (GNU ld kılavuzundaki OVERLAY örneği), `phdr_fill.ld` (`.text : { *(.text) } :text =0x90909090`). Ek:

```rust
#[test] fn file_pattern_with_dash() { assert!(debug_tree("SECTIONS { .t : { foo-bar.o(.text) } }").contains("FILE_PATTERN")); }
#[test] fn archive_member() { assert!(!debug_tree("SECTIONS { .t : { libc.a:printf.o(.text) } }").contains("ERROR")); }
#[test] fn unclosed_body_recovers() {
    let p = parse("SECTIONS { .text : { *(.text\n .data : { } }");
    assert!(!p.errors().is_empty());
    assert!(debug_tree("SECTIONS { .text : { *(.text\n .data : { } }").contains("OUTPUT_SECTION"));
}
```

- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `syntax: SECTIONS`

---

### Task 6: Tipli AST + gerçek dünya derlemi

**Files:** Create `crates/syntax/src/ast.rs`, `crates/syntax/tests/corpus.rs`, `crates/syntax/tests/corpus/{stm32f4.ld, zephyr_like.ld, linux_vmlinux_like.lds, gnu_ld_default_x86_64.x, riscv_baremetal.ld, avr.x, cortex_m_rt_link.x, cortex_m_memory.x, riscv_rt_link.x}`; Modify `crates/syntax/src/grammar/expr.rs` (ASSERT ifade olarak)

**Ek gereksinimler (Rust gömülü):**
- `ASSERT(expr, "msg")` ifade konumunda da geçerli (`. = ASSERT(…);`, `x = ASSERT(…);`) → `CALL_EXPR` (argümanlar: ifade + LITERAL). Linux vmlinux.lds ve cortex-m-rt bunu kullanır.
- `cortex_m_rt_link.x`, `riscv_rt_link.x`: cortex-m-rt / riscv-rt `link.x` yapısını taklit eder (vektör tablosu, `KEEP(*(.vector_table.reset_vector))`, `*(.text .text.*)`, `PROVIDE(Handler = DefaultHandler)` listeleri, `EXTERN(__EXCEPTIONS)`, `INCLUDE memory.x`, `INCLUDE device.x`, `. = ASSERT(…)` ve üst düzey `ASSERT`'ler, `.uninit (NOLOAD) : ALIGN(4)`, `INSERT AFTER`). Yapı uygulama sırasında crate kaynaklarına (github.com/rust-embedded/cortex-m, rust-embedded/riscv — anonim git okuma çalışıyor) bakılarak doğrulanır; metin birebir kopyalanmaz. `cortex_m_memory.x`: tipik kullanıcı `memory.x` (MEMORY + `_stack_start` gibi atamalar).

**Interfaces:**
- Produces (`ast` modülü): `trait AstNode { fn cast(SyntaxNode) -> Option<Self>; fn syntax(&self) -> &SyntaxNode; }`; tipler: `Script, MemoryRegion, OutputSection, Overlay, Phdr, VersionNode, Assignment, Provide, IncludeCmd, RegionAlias, RegionRef, LmaRegionRef, PhdrRef, CallExpr, NameRef, Name, Literal, Expr (enum)`. Erişimciler: `Script::items()`, `MemoryRegion::{name(), attrs(), origin() -> Option<Expr>, length() -> Option<Expr>}`, `OutputSection::{name(), region() , lma_region(), phdrs(), body()}`, `Assignment::{target() -> Option<NameRef>, op() -> Option<SyntaxToken>, value() -> Option<Expr>, is_provide(), is_hidden()}`, `CallExpr::{func_name() -> String, args()}`, `IncludeCmd::path() -> Option<String>`, `Name::text()`, `NameRef::text()`.

Derlem dosyaları elle yazılır, gerçek scriptlerin tipik yapılarını taklit eder (telif nedeniyle birebir kopya değil), her biri 40–200 satır, tüm dil kapsamına dokunur.

- [ ] **Step 1: Testler**

```rust
#[test] fn corpus_has_no_errors() { for f in corpus_files() { assert!(parse(&read(f)).errors().is_empty(), "{f}: {:?}", ...); } }
#[test] fn ast_memory_region() {
    let s = Script::cast(parse("MEMORY { RAM (xrw) : ORIGIN = 0x20000000, LENGTH = 128K }").syntax_node()).unwrap();
    let r = s.memory_regions().next().unwrap();
    assert_eq!(r.name().unwrap().text(), "RAM");
    assert_eq!(r.attrs().as_deref(), Some("xrw"));
}
#[test] fn ast_output_section_regions() { /* `.data : {} >RAM AT> FLASH` → region()=="RAM", lma_region()=="FLASH" */ }
#[test] fn assert_as_expression() { /* `SECTIONS { . = ASSERT(. <= 0x1000, "too big"); }` ve `x = ASSERT(1, "m");` → hata yok, CALL_EXPR */ }
#[test] fn glob_section_patterns() { /* `*(.text .text.*)`, `*(.rodata .rodata.*)`, `KEEP(*(.init_array.*))`, `*(.text.[ab]*)` → hata yok; SECTION_PATTERN metinleri ".text", ".text.*" … */ }
```

- [ ] **Step 2: FAIL** · **Step 3: AST'yi uygula; derlem hatası çıkarsa grammar'ı düzelt** · **Step 4: PASS** · **Step 5: Commit** `syntax: typed AST and corpus`

---

### Task 7: Analysis — çalışma alanı, INCLUDE grafiği, anlamsal model

**Files:** Create `crates/analysis/{Cargo.toml, src/lib.rs, src/workspace.rs, src/model.rs, src/test_utils.rs}`; Test `src/tests/model.rs`

**Interfaces:**
- Consumes: `syntax::{parse, Parse, ast::*}`.
- Produces:
  - `#[derive(Copy, Clone, Eq, Hash, PartialEq, Debug)] struct FileId(u32)`; `struct FileRange { file: FileId, range: TextRange }`.
  - `struct Analysis` (`Default`) — `fn set_file(&mut self, path: PathBuf, text: String) -> FileId` (aynı yol → aynı id), `fn remove_file(&mut self, FileId)`, `fn file_path(&self, FileId) -> &Path`, `fn file_text(&self, FileId) -> &str`, `fn parse(&self, FileId) -> &Parse`, `fn file_for_path(&self, &Path) -> Option<FileId>`.
  - `INCLUDE` çözümü: önce içeren dosyanın dizini, sonra o dosyadaki ve kök dosyadaki `SEARCH_DIR`'ler. Bellekte olmayan dosya diskten okunur (`std::fs`), başarısızsa çözümsüz.
  - `fn include_closure(&self, FileId) -> Vec<FileId>` — dosyanın kendisi + onu içeren/onun içerdiği tüm dosyalar (iki yönlü, ziyaret kümesiyle döngü güvenli).
  - `enum DefKind { Symbol, Region, Section, Phdr, VersionNode }`; `struct Def { kind, name: String, file: FileId, name_range: TextRange, full_range: TextRange }`; `struct Ref { kind, name: String, file: FileId, range: TextRange }`.
  - `fn model(&self, FileId) -> Arc<Model>` — `include_closure` üzerinden birleşik model; `Model { defs: Vec<Def>, refs: Vec<Ref> }`, `fn defs_named(&self, kind, name) -> impl Iterator<&Def>`, `fn def_at / ref_at(file, offset) -> Option<..>`. Önbellek: dosya metni değişince ilgili closure geçersizlenir (basit: herhangi bir `set_file` tüm önbelleği temizler — YAGNI).
  - Tanım kaynakları: atama hedefi / PROVIDE → Symbol; MEMORY bölgesi ve `REGION_ALIAS` ilk argümanı → Region; çıktı bölümü → Section; PHDRS → Phdr. Kullanımlar: ifadedeki NAME_REF (`ORIGIN/LENGTH` argümanı → Region, `ADDR/SIZEOF/LOADADDR/ALIGNOF` argümanı → Section, `DEFINED` → Symbol, diğer → Symbol), `>R`/`AT>R` → Region, `:phdr` → Phdr, `ENTRY(x)` → Symbol.
  - `test_utils`: `fn fixture(text: &str) -> (Analysis, FileId, TextSize)` (`$0` imleç), çok dosyalı `fn multi_fixture("//- /a.ld\n...\n//- /b.ld\n...")` — sanal yollar `/fixture/a.ld`.

- [ ] **Step 1: Testler**

```rust
#[test] fn defs_collected() { /* MEMORY RAM + .data + _sdata = . + PROVIDE(end = .) → kinds: Region, Section, Symbol, Symbol */ }
#[test] fn refs_classified() { /* `x = ORIGIN(RAM) + SIZEOF(.data);` → Ref Region "RAM", Ref Section ".data" */ }
#[test] fn include_resolved_relative() { /* a.ld: INCLUDE b.ld ; b.ld: MEMORY{RAM...} → model(a) RAM'ı içerir */ }
#[test] fn include_cycle_terminates() {
    let (an, a) = multi_fixture("//- /a.ld\nINCLUDE b.ld\nx = 1;\n//- /b.ld\nINCLUDE a.ld\n");
    assert_eq!(an.model(a).defs_named(DefKind::Symbol, "x").count(), 1);
}
```

- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** (`cargo test -p analysis`) · **Step 5: Commit** `analysis: workspace, include graph, semantic model`

---

### Task 8: İfade değerlendirici

**Files:** Create `crates/analysis/src/eval.rs`; Test `src/tests/eval.rs`

**Interfaces:**
- Produces: `fn parse_number(text: &str) -> Option<u64>`; `fn eval(analysis: &Analysis, file: FileId, expr: &ast::Expr) -> Option<u64>`; `fn region_bounds(analysis, file, name) -> Option<(u64 /*origin*/, u64 /*length*/)>`.

Sayı kuralları: `0x`/`0X` onaltılık; baştaki `0` sekizlik; sonek `h|H` onaltılık, `o|O` sekizlik, `b|B` ikilik, `d|D` onluk (önek yoksa); ardından `K` ×1024, `M` ×1024². Değerlendirilebilen: sabitler, aritmetik/mantık operatörleri (C anlamı, `checked_*`; taşma/0'a bölme → `None`), `ORIGIN`, `LENGTH`, `MIN`, `MAX`, `LOG2CEIL`, `ALIGN(x, a)` (2 argümanlı), `DEFINED` → `None` (bilinmez), değeri sabit olan semboller (özyineleme derinliği 32, döngü → `None`). `.`, `ADDR`, `SIZEOF` vb. → `None`.

- [ ] **Step 1: Testler**

```rust
#[test] fn numbers() {
    assert_eq!(parse_number("0x10"), Some(16)); assert_eq!(parse_number("010"), Some(8));
    assert_eq!(parse_number("1Fh"), Some(31)); assert_eq!(parse_number("101b"), Some(5));
    assert_eq!(parse_number("512K"), Some(524288)); assert_eq!(parse_number("2M"), Some(2097152));
    assert_eq!(parse_number("0x"), None);
}
#[test] fn origin_plus_length() { /* RAM ORIGIN 0x20000000 LENGTH 128K; `ORIGIN(RAM)+LENGTH(RAM)` → 0x20020000 */ }
#[test] fn overflow_is_none() { /* ORIGIN=0xFFFFFFFFFFFFFFFF LENGTH=1 → None */ }
#[test] fn div_by_zero_is_none() {}
#[test] fn symbol_cycle_is_none() { /* a = b; b = a; eval(a) → None */ }
#[test] fn ternary_and_compare() { /* (2 > 1) ? 10 : 20 → 10 */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `analysis: expression evaluator`

---

### Task 9: Belge tablosu + tanılama

**Files:** Create `src/docs.rs`, `src/diagnostics.rs`; Test `src/tests/diagnostics.rs`

**Interfaces:**
- Produces:
  - `docs.rs`: `struct KeywordDoc { name: &'static str, kind: DocKind /*Command|Function|SectionKeyword|MemoryAttr*/, signature: &'static str, min_args: u8, max_args: u8, doc: &'static str }`; `fn lookup(name: &str) -> Option<&'static KeywordDoc>`; `fn all() -> &'static [KeywordDoc]`. Tasarımdaki tüm komut ve fonksiyonlar listede; belge metni 1–3 Türkçe değil **İngilizce** cümle (GNU ld kılavuzu terminolojisiyle, kullanıcı başka editörlerde de kullanabilsin — uygulayıcı çağrısı).
  - `enum Severity { Error, Warning, Hint }`; `struct Diagnostic { range: TextRange, severity, code: &'static str, message: String }`; `fn diagnostics(an: &Analysis, file: FileId) -> Vec<Diagnostic>` (yalnızca `file` içindeki aralıklar).

Kodlar ve önem: `syntax` (Error), `undefined-region` (Error; dosyanın `include_closure`'ünde çözülemeyen INCLUDE varsa Warning), `undefined-phdr` (aynı kural), `overlapping-regions` (Warning, yalnız her iki bölge de tam değerlendirilebiliyorsa), `duplicate-region` (Error), `duplicate-section` (Warning), `include-not-found` (Warning — dosya `-L` yolundan veya Rust `OUT_DIR`'dan gelebilir), `undefined-symbol` (Warning; `.`, `ENTRY`, `EXTERN`, `DEFINED(x)` içi, `PROVIDE` hedefleri, `TYPE = SHT_*` ve `known_symbols` listesindekiler için uyarı yok), `unknown-function` (Error: `IDENT(` ifadede ve `docs::lookup` yok), `arg-count` (Error), `invalid-number` (Error).

`src/known_symbols.rs`: `struct KnownSymbol { name: &'static str, source: &'static str /* "cortex-m-rt" | "riscv-rt" */, doc: &'static str }`; `fn lookup_known(name: &str) -> Option<&'static KnownSymbol>`. İçerik: cortex-m-rt ve riscv-rt'nin Rust kodunda tanımlayıp linker scriptinin kullandığı semboller (ör. `Reset`, `DefaultHandler_`, `__pre_init`, `__EXCEPTIONS`, `__INTERRUPTS`, `__RESET_VECTOR`, istisna işleyici adları; riscv-rt'de `_start`, `_start_trap`, `_mp_hook`, `_setup_interrupts` vb.) — liste uygulama sırasında crate kaynaklarından (`#[no_mangle]` / `#[export_name]`, `extern "C"` tanımları) çıkarılır, tahminle yazılmaz. Task 11 hover'ı bu sembollerde `source` + `doc` gösterir.

- [ ] **Step 1: Testler** — her kod için bir pozitif ve bir negatif test; ayrıca:

```rust
#[test] fn valid_corpus_has_no_errors() { /* syntax corpus dosyaları → Severity::Error sayısı 0 */ }
#[test] fn undefined_region() { assert_codes("MEMORY{RAM:o=0,l=1K} SECTIONS{.d:{} >FLSH}", &["undefined-region"]); }
#[test] fn region_alias_counts() { assert_codes("MEMORY{RAM:o=0,l=1K} REGION_ALIAS(\"R\", RAM) SECTIONS{.d:{}>R}", &[]); }
#[test] fn overlap() { assert_codes("MEMORY{A:o=0,l=0x100 B:o=0x80,l=0x100}", &["overlapping-regions"]); }
#[test] fn touching_not_overlap() { assert_codes("MEMORY{A:o=0,l=0x100 B:o=0x100,l=0x100}", &[]); }
#[test] fn undefined_symbol_is_warning() {}
#[test] fn region_from_include() { /* bölge INCLUDE edilen dosyada → hata yok */ }
#[test] fn include_not_found_is_warning() {}
#[test] fn unresolved_include_downgrades_undefined_region() { /* `INCLUDE memory.x` (yok) + `>FLASH` → undefined-region Warning, Error değil */ }
#[test] fn cortex_m_rt_symbols_not_warned() { /* `PROVIDE(NonMaskableInt = DefaultHandler); EXTERN(__EXCEPTIONS); ENTRY(Reset);` + `x = __pre_init;` → undefined-symbol yok */ }
#[test] fn rust_corpus_no_errors() { /* cortex_m_rt_link.x yanında cortex_m_memory.x `memory.x` adıyla aynı dizinde → Severity::Error yok; device.x eksik → yalnız Warning */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `analysis: keyword docs and diagnostics`

---

### Task 10: Tamamlama + imza yardımı

**Files:** Create `src/completion.rs`, `src/signature.rs`; Tests `src/tests/{completion.rs,signature.rs}`

**Interfaces:**
- Produces:
  - `enum CompletionKind { Keyword, Function, Region, Section, Symbol, Phdr, Snippet }`; `struct CompletionItem { label: String, kind, detail: Option<String>, insert_snippet: Option<String> }`; `fn completions(an, file, offset: TextSize) -> Vec<CompletionItem>`.
  - `struct SignatureHelp { label: String, params: Vec<TextRange /*label içinde*/>, active_param: u32, doc: String }`; `fn signature_help(an, file, offset) -> Option<SignatureHelp>`.

Bağlam tespiti: imleçten önceki token'a ve ata düğümlere bakılır (CST hata düğümleri dahil). Bağlamlar: üst düzey → komut anahtar kelimeleri + `MEMORY`/`SECTIONS` snippet'leri; `>` veya `AT>` sonrası → bölgeler; çıktı bölümü sonrası `:` → phdr'ler; `ORIGIN(`/`LENGTH(` → bölgeler; `ADDR(`/`SIZEOF(`/`LOADADDR(`/`ALIGNOF(` → bölümler; diğer ifade → fonksiyonlar + semboller + `.`; bölüm gövdesi → `KEEP`, `SORT*`, `EXCLUDE_FILE`, `BYTE…`, `FILL`, `*(...)` snippet'i; bölüm özniteliği `(` → `NOLOAD, COPY, INFO, OVERLAY, READONLY`.

- [ ] **Step 1: Testler**

```rust
#[test] fn regions_after_gt() { assert_labels("MEMORY{RAM:o=0,l=1 FLASH:o=0,l=1} SECTIONS{.d:{} >$0}", &["FLASH","RAM"]); }
#[test] fn regions_after_at_gt_incomplete() { assert_labels("MEMORY{RAM:o=0,l=1} SECTIONS{.d:{} AT>$0", &["RAM"]); }
#[test] fn sections_in_sizeof() { assert_contains("SECTIONS{.text:{} x = SIZEOF($0", ".text"); }
#[test] fn top_level_keywords() { assert_contains("$0", "SECTIONS"); assert_contains("$0", "ENTRY"); }
#[test] fn body_keywords() { assert_contains("SECTIONS{.t:{ $0 }}", "KEEP"); }
#[test] fn symbols_in_expr() { assert_contains("_estack = 1; SECTIONS{ x = $0 }", "_estack"); }
#[test] fn sig_help_align_second_param() { /* `x = ALIGN(., $0` → label "ALIGN(exp, align)", active_param 1 */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `analysis: completion and signature help`

---

### Task 11: Hover + inlay hint

**Files:** Create `src/hover.rs`, `src/inlay.rs`; Tests

**Interfaces:**
- Produces: `struct HoverResult { range: TextRange, markdown: String }`; `fn hover(an, file, offset) -> Option<HoverResult>`; `struct InlayHint { offset: TextSize, label: String }`; `fn inlay_hints(an, file) -> Vec<InlayHint>`.

Hover: anahtar kelime/fonksiyon → ```` ```ld\n<signature>\n``` ```` + doc. Sembol/bölge/bölüm/phdr → tanım satırı kod bloğunda + (değerlendirilebiliyorsa) `= 0x20020000 (131200 bytes)` satırı; bölge için `origin 0x… · length 128 KiB · end 0x…`. İfade (atama değeri) üzerinde → hesaplanan değer. Boyut biçimi: 1024'e tam bölünüyorsa `N KiB`/`N MiB`, değilse bayt.
Inlay: her MEMORY bölgesinin satır sonunda `→ end 0x20020000` (değerlendirilebiliyorsa).

- [ ] **Step 1: Testler** — `hover_function_doc` (`ALIGN` → içinde "ALIGN(align)"), `hover_region_shows_end` (`0x20020000` ve `128 KiB` içerir), `hover_symbol_value` (`_estack = ORIGIN(RAM)+LENGTH(RAM);` üzerinde `_estack` kullanımı → `0x20020000`), `hover_unknown_none`, `inlay_region_end`.
- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `analysis: hover and inlay hints`

---

### Task 12: Gezinme — tanım, kullanımlar, yeniden adlandırma, semboller

**Files:** Create `src/navigation.rs`, `src/symbols.rs`; Tests

**Interfaces:**
- Produces:
  - `fn goto_definition(an, file, offset) -> Vec<FileRange>` (INCLUDE yolunda → hedef dosyanın başı)
  - `fn references(an, file, offset, include_declaration: bool) -> Vec<FileRange>`
  - `fn prepare_rename(an, file, offset) -> Option<TextRange>`; `fn rename(an, file, offset, new_name: &str) -> Result<Vec<(FileId, TextRange, String)>, String>` — anahtar kelime/fonksiyon üzerinde ve geçersiz yeni adda (`IDENT` lex'i tek token değilse) `Err`.
  - `enum SymbolKind { Region, Section, Symbol, Phdr, VersionNode, Block /*MEMORY, SECTIONS…*/ }`; `struct DocumentSymbol { name, kind, range, selection_range, children: Vec<DocumentSymbol> }`; `fn document_symbols(an, file) -> Vec<DocumentSymbol>` (MEMORY > bölgeler; SECTIONS > çıktı bölümleri > içlerindeki sembol atamaları); `fn workspace_symbols(an, query: &str) -> Vec<(String, SymbolKind, FileRange)>` (alt dize, büyük/küçük harf duyarsız).

- [ ] **Step 1: Testler** — `goto_region_from_gt`, `goto_symbol_across_include`, `goto_include_path`, `references_region_all_kinds` (`>RAM`, `AT>RAM`, `ORIGIN(RAM)` hepsi), `rename_region_across_files`, `rename_keyword_rejected`, `rename_invalid_name_rejected` (`"a b"`), `document_symbols_tree`, `outline_survives_unclosed_brace`, `workspace_symbols_query`.
- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `analysis: navigation and symbols`

---

### Task 13: Katlama, anlamsal token'lar, biçimlendirici

**Files:** Create `src/folding.rs`, `src/semantic_tokens.rs`, `src/format.rs`; Tests

**Interfaces:**
- Produces:
  - `fn folding_ranges(an, file) -> Vec<TextRange>` — her `{…}` bloğu (çok satırlıysa) ve çok satırlı yorumlar.
  - `enum TokenType { Keyword, Function, Region, Section, Symbol, Number, String, Comment, Operator, Phdr }` (sıra = LSP legend sırası); `fn semantic_tokens(an, file) -> Vec<(TextRange, TokenType)>` (sıralı, çakışmasız).
  - `fn format(an, file) -> Option<String>` — sözdizimi hatası varsa `None` (dokunmaz).

Biçim kuralları: bloğun içi 4 boşluk; `{` aynı satırda; her ifade/komut kendi satırında; ikili operatör ve `=` etrafında tek boşluk; `,` sonrası tek boşluk, öncesi yok; parantez içi boşluksuz; boş satırlar en fazla 1'e indirgenir; yorumlar yerinde ve kendi girintisiyle korunur; satır sonu boşlukları silinir; dosya tek `\n` ile biter.

- [ ] **Step 1: Testler** — `folding_sections_block`, `semantic_kinds` (`>RAM` içindeki `RAM` → Region, `ALIGN` → Function), `format_basic` (expect snapshot), `format_preserves_comments`, `format_idempotent` (derlem dosyalarında `format(format(x)) == format(x)`), `format_semantics_preserved` (derlem: trivia hariç token dizisi eşit), `format_refuses_on_error`.
- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** · **Step 5: Commit** `analysis: folding, semantic tokens, formatter`

---

### Task 14: LSP sunucusu

**Files:** Create `crates/lsp/{Cargo.toml, src/main.rs, src/server.rs, src/line_index.rs, src/convert.rs}`, `crates/lsp/tests/smoke.rs`

**Interfaces:**
- Consumes: `analysis` crate'inin tüm `pub fn`'leri (yukarıdaki task'lar).
- Produces: `linkerscript-lsp` ikilisi (stdio). `--version` bayrağı sürümü yazar ve çıkar.
  - `struct LineIndex` — `fn new(text) -> Self; fn position(&self, TextSize) -> lsp_types::Position /*UTF-16*/; fn offset(&self, Position) -> Option<TextSize>`.
  - `Backend { client, state: tokio::sync::RwLock<Analysis> }` + `impl LanguageServer`.

Yetenekler: tam metin senkronizasyonu; `completion` (tetikleyiciler `>`, `(`, `:`, `.`), `hover`, `signatureHelp` (`(`, `,`), `definition`, `references`, `rename` (+prepare), `documentSymbol`, `workspaceSymbol`, `foldingRange`, `semanticTokensProvider` (full), `documentFormatting`, `inlayHint`. Her `didOpen/didChange/didSave`'de açık dosyaların hepsi için tanılama yeniden yayınlanır (INCLUDE etkisi). `didClose` → tanılamalar temizlenir. URI ↔ yol `Url::to_file_path`.

- [ ] **Step 1: Testler**

```rust
// line_index unit
#[test] fn utf16_after_non_ascii() { /* "/* ğ🙂 */\nRAM" → offset of 'R' ↔ Position{line:1, character:0}; '🙂' 2 UTF-16 birimi */ }
// smoke.rs: ikiliyi `env!("CARGO_BIN_EXE_linkerscript-lsp")` ile başlat, JSON-RPC çerçeveleri yaz/oku
#[test] fn initialize_and_diagnostics() { /* initialize → capabilities.hover_provider var; didOpen ">FLSH" → publishDiagnostics içinde "undefined-region" */ }
#[test] fn completion_roundtrip() { /* didOpen + completion at `>|` → "RAM" etiketi */ }
#[test] fn shutdown_exit() { /* shutdown → null sonuç; exit → süreç 0 ile biter */ }
```

- [ ] **Step 2: FAIL** · **Step 3: Uygula** · **Step 4: PASS** (`cargo test --workspace`) · **Step 5: Commit** `lsp: tower-lsp server`

---

### Task 15: Zed eklentisi + README

**Files:** Create `zed-extension/{extension.toml, Cargo.toml, src/lib.rs, languages/linkerscript/{config.toml, highlights.scm, brackets.scm, outline.scm, indents.scm}}`, `README.md`

**Interfaces:**
- Consumes: `linkerscript-lsp` ikili adı.
- Produces: Zed dev eklentisi.

`extension.toml`: `id = "linkerscript-lsp"`, `name = "Linker Script (LSP)"`, `[grammars.linkerscript]` → `tree-sitter-linkerscript` deposu + sabit commit (uygulama sırasında doğrulanır; erişilemezse kullanıcıya sorulur), `[language_servers.linkerscript-lsp] languages = ["Linker Script"]`. `config.toml`: `name = "Linker Script"`, `grammar = "linkerscript"`, `path_suffixes = ["ld", "lds", "x"]`, `line_comments = []`, `block_comment = ["/* ", " */"]`, `brackets` `{}`/`()`/`[]`. `src/lib.rs`: `language_server_command` → `worktree.which("linkerscript-lsp")`, yoksa açıklayıcı hata ("`cargo install --path crates/lsp` ile kurun"). `.scm` sorguları seçilen dilbilgisinin düğüm adlarıyla yazılır; anlamsal renklendirme LSP'den geldiği için `highlights.scm` temel düzeyde kalabilir.

- [ ] **Step 1: Doğrulama** — `rustup target add wasm32-wasip2` (veya `zed_extension_api`'nin istediği hedef) ve `cargo build --target <hedef> --manifest-path zed-extension/Cargo.toml` başarılı.
- [ ] **Step 2: Dilbilgisi sorguları** — dilbilgisini indirip `tree-sitter` CLI ile derlem dosyalarında `highlights.scm` sorgusunu çalıştır (`tree-sitter query`), sorgu hatası yok.
- [ ] **Step 3: README** — kurulum: `cargo install --path crates/lsp`, Zed'de *zed: install dev extension* → `zed-extension/`; özellik listesi; diğer editörler (Neovim `vim.lsp.config`, Helix `languages.toml`) için kısa örnek.
- [ ] **Step 4: Commit** `zed: extension and README`

---

### Task 16: Son doğrulama

- [ ] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` — hepsi temiz.
- [ ] `cargo install --path crates/lsp --root <scratch>` ve ikiliyi smoke testiyle bir derlem dosyasında çalıştır: tanılama 0 hata.
- [ ] Commit `chore: final verification fixes` (gerekirse).

---

### Task 17: Ölçüme dayalı optimizasyon

**Files:** Create `crates/analysis/benches/analysis.rs` (`criterion`, dev-dep), `crates/syntax/benches/parse.rs`, `crates/analysis/tests/perf_inputs.rs` (büyük girdi üreticisi); Modify `Cargo.toml` (`[profile.release] lto = "fat", codegen-units = 1, strip = true`), `crates/analysis/src/{lib.rs,workspace.rs,model.rs}` ve ölçümün gösterdiği sıcak noktalar.

**Interfaces:**
- Consumes: tüm `analysis` API'si (değişmez — optimizasyon dışarıdan görünen davranışı değiştirmez).
- Produces: `fn generate_large_script(lines: usize) -> String` (test/bench yardımcısı; MEMORY + yüzlerce çıktı bölümü + atamalar + INCLUDE zinciri).

Ölçümler (önce/sonra tablo halinde rapora): (a) `parse` 50 000 satır; (b) `diagnostics` 50 000 satır; (c) tipik dosyada (stm32f4.ld, cortex_m_rt_link.x) tek karakter düzenleme → `set_file` + `diagnostics` + `completions`; (d) 20 dosyalık INCLUDE zincirinde bir dosya değişince yeniden hesap. Hedef: (c) < 10 ms (release). Önbellek: `set_file` yalnız o dosyanın ve `include_closure`'ündeki dosyaların modelini geçersiz kılar.

- [ ] **Step 1: Bench + girdi üreticisi; temel ölçümleri al** (`cargo bench -p analysis`, `cargo bench -p syntax`) — rapora yaz.
- [ ] **Step 2: Test** — `cache_invalidation_scoped`: iki bağımsız dosya; birini değiştir → diğerinin `Arc<Model>`'i aynı işaretçi (`Arc::ptr_eq`). `edit_latency_budget` (yalnız `--release` ile, `#[ignore]` değil ama debug'da atlanır): (c) senaryosu < 10 ms.
- [ ] **Step 3: FAIL → önbellek kapsamını daralt → PASS.**
- [ ] **Step 4: Profil** (`cargo flamegraph` yoksa `perf`) ile en pahalı 3 noktayı bul, her biri için ayrı commit; her commit sonrası bench + `cargo test --workspace` yeşil.
- [ ] **Step 5: Release profili** — LTO/codegen-units/strip; ikili boyutu öncesi/sonrası.
- [ ] **Step 6: Commit** `perf: scoped cache invalidation, release profile, hot-path fixes`
