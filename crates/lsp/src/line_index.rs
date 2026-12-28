//! Conversion between byte offsets and LSP positions.

use std::sync::Arc;

use analysis::{TextRange, TextSize};
use tower_lsp_server::ls_types::{Position, Range};

/// What the `character` of an LSP position counts, as negotiated with the
/// client at initialization.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum PositionEncoding {
    /// Bytes of UTF-8.
    Utf8,
    /// UTF-16 code units, the LSP default.
    #[default]
    Utf16,
}

impl PositionEncoding {
    /// How many units `text` takes.
    pub fn width(self, text: &str) -> u32 {
        let units = match self {
            PositionEncoding::Utf8 => text.len(),
            PositionEncoding::Utf16 => text.encode_utf16().count(),
        };
        // A text has at most `u32::MAX` bytes, as offsets are `u32`.
        u32::try_from(units).unwrap_or(u32::MAX)
    }

    fn char_width(self, c: char) -> u32 {
        match self {
            PositionEncoding::Utf8 => c.len_utf8() as u32,
            PositionEncoding::Utf16 => c.len_utf16() as u32,
        }
    }
}

/// Cached line and wide-character tables for a document, independent of a
/// borrowed `&str` so it can be cached per file across requests.
#[derive(Clone, Debug)]
pub struct LineIndexData {
    encoding: PositionEncoding,
    text_len: usize,
    /// The offset of the start of each line; the first is 0.
    line_starts: Vec<TextSize>,
    /// With UTF-16, where each character starts that takes fewer units
    /// than bytes (each non-ASCII one), in order; empty with UTF-8.
    wide_chars: Vec<TextSize>,
    /// How many units fewer than bytes the characters of `wide_chars`
    /// before each index take together; one more entry than `wide_chars`.
    /// So a position costs no count over a long line.
    fewer_units: Vec<u32>,
}

impl LineIndexData {
    pub fn new(text: &str, encoding: PositionEncoding) -> LineIndexData {
        let mut line_starts = vec![TextSize::from(0)];
        let bytes = text.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            let ends_line = b == b'\n' || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n'));
            if ends_line {
                let Some(next) = i.checked_add(1).and_then(|n| u32::try_from(n).ok()) else {
                    break;
                };
                line_starts.push(TextSize::from(next));
            }
        }
        let mut wide_chars = Vec::new();
        let mut fewer_units = vec![0];
        if encoding == PositionEncoding::Utf16 && !text.is_ascii() {
            let mut total: u32 = 0;
            for (i, c) in text.char_indices().filter(|(_, c)| !c.is_ascii()) {
                let Ok(offset) = u32::try_from(i) else {
                    break;
                };
                wide_chars.push(TextSize::from(offset));
                total = total.saturating_add((c.len_utf8() - c.len_utf16()) as u32);
                fewer_units.push(total);
            }
        }
        LineIndexData {
            encoding,
            text_len: text.len(),
            line_starts,
            wide_chars,
            fewer_units,
        }
    }

    pub fn encoding(&self) -> PositionEncoding {
        self.encoding
    }

    pub fn text_len(&self) -> usize {
        self.text_len
    }
}

/// Where the lines of a text start, to convert offsets in it to positions
/// and back. Lines end with `\n`, `\r\n` or `\r`, as LSP counts them.
pub struct LineIndex<'a> {
    text: &'a str,
    data: Arc<LineIndexData>,
}

impl<'a> LineIndex<'a> {
    pub fn new(text: &'a str, encoding: PositionEncoding) -> LineIndex<'a> {
        LineIndex {
            text,
            data: Arc::new(LineIndexData::new(text, encoding)),
        }
    }

    /// Reconstructs a [`LineIndex`] from previously computed [`LineIndexData`]
    /// for the exact same `text`.
    pub fn from_data(text: &'a str, data: Arc<LineIndexData>) -> LineIndex<'a> {
        debug_assert_eq!(text.len(), data.text_len);
        LineIndex { text, data }
    }

    fn text_end(&self) -> TextSize {
        TextSize::from(u32::try_from(self.text.len()).unwrap_or(u32::MAX))
    }

    /// How many units of the encoding the text from `start` to `end`, both
    /// at the start of a character, takes.
    fn units_between(&self, start: TextSize, end: TextSize) -> u32 {
        if end <= start {
            return 0;
        }
        let fewer_before = |offset: TextSize| {
            self.data.fewer_units[self.data.wide_chars.partition_point(|&c| c < offset)]
        };
        u32::from(end - start).saturating_sub(fewer_before(end) - fewer_before(start))
    }

    pub fn text(&self) -> &'a str {
        self.text
    }

    /// The position of `offset`. An offset past the end of the text is
    /// taken as the end, one inside a character as the start of it.
    pub fn position(&self, offset: TextSize) -> Position {
        let offset = self.char_start(offset);
        let line = self
            .data
            .line_starts
            .partition_point(|&start| start <= offset)
            - 1;
        let start = self.data.line_starts[line];
        Position::new(line as u32, self.units_between(start, offset))
    }

    /// The offset of `position`, never failing on positions a stale client
    /// sends: a character past the end of its line is taken as the end of
    /// the line (before its line break), a line past the last one as the
    /// end of the text, and a position inside a character as the start of
    /// it.
    pub fn offset(&self, position: Position) -> TextSize {
        let Some(&start) = self.data.line_starts.get(position.line as usize) else {
            return self.text_end();
        };
        let end = self
            .data
            .line_starts
            .get(position.line as usize + 1)
            .copied()
            .unwrap_or_else(|| self.text_end());
        let line = self.text[usize::from(start)..usize::from(end)].trim_end_matches(['\n', '\r']);
        let mut units = 0u32;
        for (i, c) in line.char_indices() {
            units = units.saturating_add(self.data.encoding.char_width(c));
            if units > position.character {
                return start + TextSize::from(u32::try_from(i).unwrap_or(u32::MAX));
            }
        }
        start + TextSize::from(u32::try_from(line.len()).unwrap_or(u32::MAX))
    }

    pub fn range(&self, range: TextRange) -> Range {
        Range::new(self.position(range.start()), self.position(range.end()))
    }

    /// How many units of the encoding `range` takes.
    pub fn width(&self, range: TextRange) -> u32 {
        self.units_between(self.char_start(range.start()), self.char_start(range.end()))
    }

    /// Splits `range` along line boundaries (`\r\n`, `\n`, `\r`), omitting
    /// line breaks and empty segments.
    pub fn split_lines(&self, range: TextRange) -> impl Iterator<Item = TextRange> + '_ {
        let start = self.char_start(range.start());
        let end = self.char_start(range.end());
        let (start_line, end_line) = if end > start {
            let s = self.data.line_starts.partition_point(|&o| o <= start) - 1;
            let e = self.data.line_starts.partition_point(|&o| o <= end) - 1;
            (s, e + 1)
        } else {
            (0, 0)
        };
        (start_line..end_line).filter_map(move |line| {
            let line_start = self.data.line_starts[line];
            let line_end = self
                .data
                .line_starts
                .get(line + 1)
                .copied()
                .unwrap_or_else(|| self.text_end());
            let line_text = &self.text[usize::from(line_start)..usize::from(line_end)];
            let trimmed_len = line_text.trim_end_matches(['\n', '\r']).len();
            let content_end = line_start + TextSize::from(trimmed_len as u32);
            let seg_start = start.max(line_start);
            let seg_end = end.min(content_end);
            (seg_end > seg_start).then(|| TextRange::new(seg_start, seg_end))
        })
    }

    /// `offset` within the text, moved back to the start of the character
    /// it is in.
    fn char_start(&self, offset: TextSize) -> TextSize {
        let mut offset = usize::from(offset)
            .min(self.text.len())
            .min(u32::MAX as usize);
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        TextSize::from(offset as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offset_of(text: &str, needle: &str) -> TextSize {
        TextSize::try_from(text.find(needle).unwrap()).unwrap()
    }

    #[test]
    fn utf16_after_non_ascii() {
        let text = "/* ğ🙂 */\nRAM";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let r = offset_of(text, "RAM");
        assert_eq!(index.position(r), Position::new(1, 0));
        assert_eq!(index.offset(Position::new(1, 0)), r);
        // `ğ` is one UTF-16 unit, `🙂` two.
        let after_emoji = offset_of(text, " */");
        assert_eq!(index.position(after_emoji), Position::new(0, 6));
        assert_eq!(index.offset(Position::new(0, 6)), after_emoji);
        assert_eq!(index.position(TextSize::of(text)), Position::new(1, 3));
    }

    #[test]
    fn utf8_counts_bytes() {
        let text = "/* ğ🙂 */\nRAM";
        let index = LineIndex::new(text, PositionEncoding::Utf8);
        let after_emoji = offset_of(text, " */");
        assert_eq!(index.position(after_emoji), Position::new(0, 9));
        assert_eq!(index.offset(Position::new(0, 9)), after_emoji);
        assert_eq!(
            index.offset(Position::new(1, 2)),
            offset_of(text, "RAM") + TextSize::from(2)
        );
    }

    #[test]
    fn positions_inside_a_character_go_to_its_start() {
        let text = "a🙂b";
        let emoji = TextSize::from(1);
        let utf16 = LineIndex::new(text, PositionEncoding::Utf16);
        assert_eq!(utf16.offset(Position::new(0, 2)), emoji);
        let utf8 = LineIndex::new(text, PositionEncoding::Utf8);
        assert_eq!(utf8.offset(Position::new(0, 3)), emoji);
        assert_eq!(utf8.position(TextSize::from(3)), Position::new(0, 1));
    }

    #[test]
    fn out_of_range_positions_are_clamped() {
        let text = "ab\r\ncd\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        // Past the end of a line: its end, before the line break.
        assert_eq!(index.offset(Position::new(0, 99)), TextSize::from(2));
        assert_eq!(index.offset(Position::new(1, 99)), TextSize::from(6));
        // The empty last line, and lines past it: the end of the text.
        assert_eq!(index.offset(Position::new(2, 0)), TextSize::from(7));
        assert_eq!(index.offset(Position::new(2, 5)), TextSize::from(7));
        assert_eq!(index.offset(Position::new(1000, 1000)), TextSize::from(7));
        // Offsets past the end of the text: the end.
        assert_eq!(index.position(TextSize::from(100)), Position::new(2, 0));
    }

    #[test]
    fn every_line_break_ends_a_line() {
        let text = "a\nb\r\nc\rd";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        for (line, needle) in ["a", "b", "c", "d"].into_iter().enumerate() {
            let offset = offset_of(text, needle);
            assert_eq!(index.position(offset), Position::new(line as u32, 0));
            assert_eq!(index.offset(Position::new(line as u32, 0)), offset);
        }
        // `\r\n` is one line break: its `\n` is still on the line of `b`.
        assert_eq!(index.position(TextSize::from(4)), Position::new(1, 2));
    }

    #[test]
    fn positions_count_the_units_from_the_line_start() {
        let text = "a ğ\r\n🙂 b\ncç🙂d\re\u{feff}\n\nü";
        for encoding in [PositionEncoding::Utf16, PositionEncoding::Utf8] {
            let index = LineIndex::new(text, encoding);
            for (offset, _) in text.char_indices().chain([(text.len(), ' ')]) {
                // The breaks before `offset`; a `\r` of `\r\n` is none.
                let breaks: Vec<usize> = text[..offset]
                    .match_indices(['\n', '\r'])
                    .filter(|&(i, m)| !(m == "\r" && text[i + 1..].starts_with('\n')))
                    .map(|(i, _)| i)
                    .collect();
                let line_start = breaks.last().map_or(0, |i| i + 1);
                let width = encoding.width(&text[line_start..offset]);
                let expected = Position::new(breaks.len() as u32, width);
                let offset = TextSize::from(offset as u32);
                assert_eq!(index.position(offset), expected, "{offset:?} {encoding:?}");
                // Between the `\r` and `\n` of a line break, the position
                // is that of the `\r`.
                if !text[..usize::from(offset)].ends_with('\r') {
                    assert_eq!(index.offset(expected), offset, "{expected:?} {encoding:?}");
                }
            }
        }
    }

    #[test]
    fn empty_text() {
        let index = LineIndex::new("", PositionEncoding::Utf16);
        assert_eq!(index.position(TextSize::from(0)), Position::new(0, 0));
        assert_eq!(index.offset(Position::new(3, 4)), TextSize::from(0));
    }

    #[test]
    fn width_of_ranges() {
        let text = "x 🙂ğ y";
        let range = TextRange::new(TextSize::from(2), TextSize::from(8));
        assert_eq!(
            LineIndex::new(text, PositionEncoding::Utf16).width(range),
            3
        );
        assert_eq!(LineIndex::new(text, PositionEncoding::Utf8).width(range), 6);
        assert_eq!(PositionEncoding::Utf16.width("ğ🙂"), 3);
        assert_eq!(PositionEncoding::Utf8.width("ğ🙂"), 6);
    }

    #[test]
    fn split_lines_handles_all_line_endings() {
        let text = "/* a\r\nb\rc\n\nd */";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let whole = TextRange::up_to(TextSize::of(text));
        let slices: Vec<&str> = index.split_lines(whole).map(|r| &text[r]).collect();
        assert_eq!(slices, ["/* a", "b", "c", "d */"]);

        // Reusing cached `LineIndexData` produces the same positions.
        let data = Arc::new(LineIndexData::new(text, PositionEncoding::Utf16));
        let cached = LineIndex::from_data(text, data);
        assert_eq!(cached.position(offset_of(text, "c")), Position::new(2, 0));
        assert_eq!(
            cached.position(offset_of(text, "d */")),
            Position::new(4, 0)
        );
    }
}
