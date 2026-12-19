# Linker Script Dil Sunucusu (Rust) + Zed Eklentisi — Tasarım

Tarih: 2026-12-19

## Amaç ve neden

GNU ld linker scriptlerinde (`.ld`, `.lds`, `.x`) MEMORY / SECTIONS / sembol
hataları ancak link aşamasında ortaya çıkıyor. Hedef: bu hataları yazarken
editörde görmek, scriptler içinde hızlı gezinmek ve hesaplanan adresleri anında
görebilmek. Birincil ortam **Zed**; sunucu editörden bağımsız (LSP standardı)
olduğu için Neovim/Helix'te de çalışmalı.

## Hedefler

- GNU ld linker script dilinin tamamını ayrıştırmak (aşağıdaki kapsam listesi).
- Zed'de kurulup kullanılabilen bir eklenti + `linkerscript-lsp` programı.
- Hatalı / yarım yazılmış kodda bile çalışan (hata toleranslı) ayrıştırma.

## Hedef olmayanlar

- Gerçek bir linker olmak (nesne dosyalarını okumak, gerçek yerleşim hesaplamak).
- Komut satırı seçeneklerini (`-T`, `--defsym`) veya derleme sistemini anlamak.
- Renklendirme dilbilgisini sıfırdan yazmak (mevcut tree-sitter dilbilgisi kullanılır).

## Kaçınılacaklar (çalışsa bile başarısızlık sayılır)

- Geçerli GNU ld scriptlerinde yanlış hata göstermek (false positive). Emin
  olunamayan denetimler uyarı (warning) olmalı, hata değil.
- Bilinmeyen sözdiziminde çökmek veya dosyanın geri kalanını işlemeyi bırakmak.
- Biçimlendiricinin yorumları ya da anlamı değiştirmesi.

## Kısıtlar

- Dil: Rust (stable). Sunucu: `tower-lsp` + `tokio`. Sözdizimi ağacı: `rowan`.
- Zed eklentisi: Rust → WASM, `zed_extension_api`; renklendirme için mevcut
  `tree-sitter-linkerscript` dilbilgisi.
- Sunucu programı eklenti tarafından PATH'te bulunur (`cargo install`).

## Yaklaşımlar

1. **Kendi Zed eklentimiz + ayrı Rust sunucu, elle yazılmış ayrıştırıcı +
   rowan (SEÇİLEN).** Hata toleransı, kesin hata konumları, güvenilir
   biçimlendirme/yeniden adlandırma. Bedeli: ayrıştırıcının elle yazılması.
2. Mevcut `linkerscript-zed` eklentisini çatallamak — başkasının deposuna
   bağımlılık ve mağazada çakışma; reddedildi.
3. Sunucuda tree-sitter kullanmak — kaba hata mesajları, dilbilgisi
   eksiklerine bağımlılık; "tam" hedefine ters; reddedildi.

Kullanıcı 1. yaklaşımı seçti (A + 1).

## Dil kapsamı

- Komutlar: `ENTRY`, `INCLUDE`, `INPUT`, `GROUP`, `AS_NEEDED`, `OUTPUT`,
  `SEARCH_DIR`, `STARTUP`, `OUTPUT_FORMAT`, `OUTPUT_ARCH`, `TARGET`,
  `REGION_ALIAS`, `ASSERT`, `EXTERN`, `FORCE_COMMON_ALLOCATION`,
  `INHIBIT_COMMON_ALLOCATION`, `FORCE_GROUP_ALLOCATION`, `INSERT AFTER/BEFORE`,
  `NOCROSSREFS`, `NOCROSSREFS_TO`, `LD_FEATURE`.
- `MEMORY { name (attr) : ORIGIN/org/o = expr, LENGTH/len/l = expr }`.
- `SECTIONS`: çıktı bölümü tam sözdizimi
  (`name [addr] [(type)] : [AT(lma)] [ALIGN()] [ALIGN_WITH_INPUT] [SUBALIGN()]
  [ONLY_IF_RO|ONLY_IF_RW] { ... } [>region] [AT>lma_region] [:phdr...] [=fill]`),
  girdi bölümü tanımları (`*(.text*)`, `KEEP`, `EXCLUDE_FILE`, `SORT*`,
  `INPUT_SECTION_FLAGS`, `COMMON`, `archive:member`), veri komutları
  (`BYTE/SHORT/LONG/QUAD/SQUAD`, `FILL`), `CREATE_OBJECT_SYMBOLS`,
  `CONSTRUCTORS`, `/DISCARD/`, `OVERLAY`, `. = ...` atamaları.
- Atamalar: `=`, `+=`, `-=`, `*=`, `/=`, `<<=`, `>>=`, `&=`, `|=`, `^=`,
  `HIDDEN`, `PROVIDE`, `PROVIDE_HIDDEN`.
- `PHDRS`, `VERSION { ... }` blokları.
- İfadeler: C öncelik kuralları, `?:`, sayı sonekleri (`K`, `M`, sekizlik/onaltılık,
  `h`/`o`/`b` sonekleri), yerleşik fonksiyonlar: `ABSOLUTE`, `ADDR`, `ALIGN`
  (1 ve 2 argümanlı), `ALIGNOF`, `BLOCK`, `DATA_SEGMENT_ALIGN/END/RELRO_END`,
  `DEFINED`, `LENGTH`, `LOADADDR`, `LOG2CEIL`, `MAX`, `MIN`, `NEXT`, `ORIGIN`,
  `SEGMENT_START`, `SIZEOF`, `SIZEOF_HEADERS`, `CONSTANT(MAXPAGESIZE|COMMONPAGESIZE)`.
- Yorumlar `/* */`; dosya adı/sembol sözcük kuralları GNU ld ile uyumlu
  (ör. `.text.*`, `*crtbegin.o`).

## Özellikler

- **Tanılama (diagnostics):** sözdizimi hataları (toleranslı, devam eder);
  tanımsız bellek bölgesi (`>REGION`, `AT>`, `REGION_ALIAS`); tanımsız PHDR;
  örtüşen MEMORY bölgeleri (sabit değerlendirilebiliyorsa); yinelenen MEMORY /
  çıktı bölümü adları (uyarı); `INCLUDE` dosyası bulunamadı (uyarı — dosya
  linker'ın `-L` arama yolundan ya da derleme çıktısından, ör. Rust `OUT_DIR`,
  gelebilir); dosyada hiç tanımlanmamış sembol kullanımı (uyarı — semboller
  nesne dosyalarından gelebilir); bilinmeyen fonksiyon/yanlış argüman sayısı.
  Bir dosyada çözülemeyen `INCLUDE` varsa, tanımsız bölge/PHDR hataları da
  uyarıya düşer (tanım eksik dosyada olabilir).
- **Tamamlama:** bağlama duyarlı — üst düzey komutlar; `>`/`AT>` sonrası bölge
  adları; `:` sonrası PHDR adları; ifade içinde fonksiyonlar + semboller +
  bölüm adları (`ADDR(`, `SIZEOF(` içinde bölümler; `ORIGIN(`, `LENGTH(` içinde
  bölgeler); çıktı bölümü gövdesinde `KEEP`, `SORT`, yaygın girdi kalıpları.
- **Hover:** her anahtar kelime/fonksiyon için kısa belge; semboller, bölgeler
  ve bölümler için tanım satırı; sabit ifadelerin hesaplanmış değeri
  (`0x20020000 (128 KiB)`).
- **Gezinme:** tanıma git, tüm kullanımlar, yeniden adlandırma (sembol, bölge,
  bölüm, PHDR) — `INCLUDE` ile bağlı dosyalar dahil; belge sembolleri (outline);
  çalışma alanı sembol araması.
- **Diğer:** katlama aralıkları, anlamsal renklendirme (semantic tokens),
  biçimlendirme (tüm belge), inlay hint (MEMORY bölgelerinin yanında bitiş
  adresi/boyut), imza yardımı (signature help) fonksiyonlar için.

## Rust gömülü projeleri (cortex-m-rt, riscv-rt)

- `memory.x` / `link.x` tarzı dosyalar (`.x` uzantısı) birinci sınıf hedef:
  bu dosyalardaki tüm yapılar (ör. `. = ASSERT(…)` ifade olarak,
  `KEEP(*(.vector_table.reset_vector))`, `*(.text .text.*)`, `PROVIDE(X = DefaultHandler)`,
  `INSERT AFTER`, `EXTERN(__EXCEPTIONS)`) hatasız ayrıştırılır.
- cortex-m-rt ve riscv-rt'nin Rust kodunda (`#[no_mangle]`, `#[export_name]`)
  tanımladığı ve linker scriptlerinin kullandığı semboller bilinen semboller
  listesindedir: bunlar için "tanımsız sembol" uyarısı verilmez; hover'da
  hangi crate'ten geldiği yazılır. Liste crate kaynaklarından çıkarılır.
- Bu tarz dosyalar için elle yazılmış derlem örnekleri (birebir kopya değil).

## Performans

- Son aşamada ölçüme dayalı optimizasyon: büyük (≈50 000 satır) ve gerçekçi
  scriptlerle ayrıştırma, tanılama, tamamlama süreleri ölçülür; hedef, tipik
  dosyada her düzenlemeden sonra tanılama + tamamlama yanıtının 10 ms altında
  kalması.
- Analiz önbelleği yalnızca değişen dosyayı ve onunla INCLUDE bağı olan
  dosyaları geçersiz kılar.
- `release` profilinde LTO, `codegen-units = 1`, `strip`.
- Her optimizasyon öncesi/sonrası ölçümle kanıtlanır.

## Mimari

Cargo çalışma alanı:

- `crates/syntax` — lexer, olay tabanlı hata toleranslı ayrıştırıcı, `rowan`
  CST, tipli AST sarmalayıcıları.
- `crates/analysis` — anlamsal model (semboller, bölgeler, bölümler, PHDR'ler,
  INCLUDE grafiği), ifade değerlendirici, tanılama ve her LSP özelliğinin saf
  fonksiyonları (LSP tiplerinden bağımsız, kolay test edilir).
- `crates/lsp` — `linkerscript-lsp` ikili programı; `tower-lsp` ile belge
  deposu, artımlı olmayan (tam metin) senkronizasyon, analizi çağırma.
- `zed-extension/` — `extension.toml`, `languages/linkerscript/config.toml`,
  tree-sitter sorguları (`highlights.scm` vb.), WASM eklenti kodu (PATH'ten
  `linkerscript-lsp` bulur).

## Test

- Ayrıştırıcı: anlık görüntü (snapshot, `expect-test`) testleri; her hatalı
  girdide çökmeme.
- Analiz: her özellik için birim testleri (imleç işaretli test metinleri).
- Gerçek dünya derlemi: STM32/Cortex-M, Zephyr tarzı, Linux kernel tarzı,
  GNU ld varsayılan script tarzı örnekler — sıfır sözdizimi hatası beklenir.
- LSP uçtan uca: sunucuyu stdin/stdout üzerinden süren birkaç duman testi.

## Uygulayıcıya bırakılanlar

- Hata kurtarma noktalarının ayrıntısı, biçimlendirici stil kuralları
  (4 boşluk girinti varsayılanı), belge metinlerinin içeriği.
- Tree-sitter dilbilgisinin tam deposu/commit'i (eklentide sabitlenir).
- Lisans: MIT (varsayılan çağrı).
