//! Conversion of the results of the analysis to LSP types.
//!
//! Kinds without an LSP counterpart are mapped to the closest one:
//!
//! | analysis              | completion item kind | symbol kind  |
//! |-----------------------|----------------------|--------------|
//! | memory region         | `Module`             | `Module`     |
//! | output section        | `Struct`             | `Struct`     |
//! | symbol                | `Variable`           | `Variable`   |
//! | segment (`PHDRS`)     | `EnumMember`         | `EnumMember` |
//! | version node          | -                    | `Package`    |
//! | block (`MEMORY`, ...) | -                    | `Namespace`  |
//!
//! Semantic tokens use the standard token types `keyword`, `function`,
//! `variable` (symbols), `number`, `string`, `comment` and `operator`, and
//! the custom types `region`, `section` and `phdr`.

use std::collections::HashMap;

use analysis::{CompletionKind, Severity, SymbolKind, TextRange, TokenType};
use tower_lsp_server::ls_types as lsp;

use crate::line_index::{LineIndex, PositionEncoding};

/// The `source` of every diagnostic.
pub const DIAGNOSTIC_SOURCE: &str = "linkerscript";

pub fn diagnostic(index: &LineIndex, diagnostic: analysis::Diagnostic) -> lsp::Diagnostic {
    let severity = match diagnostic.severity {
        Severity::Error => lsp::DiagnosticSeverity::ERROR,
        Severity::Warning => lsp::DiagnosticSeverity::WARNING,
    };
    lsp::Diagnostic {
        range: index.range(diagnostic.range),
        severity: Some(severity),
        code: Some(lsp::NumberOrString::String(diagnostic.code.to_string())),
        source: Some(DIAGNOSTIC_SOURCE.to_string()),
        message: diagnostic.message,
        ..lsp::Diagnostic::default()
    }
}

/// The quick fix `action`, which fixes `diagnostic`, with its edits as
/// `changes`.
pub fn code_action(
    action: analysis::CodeAction,
    diagnostic: lsp::Diagnostic,
    changes: HashMap<lsp::Uri, Vec<lsp::TextEdit>>,
) -> lsp::CodeAction {
    lsp::CodeAction {
        title: action.title,
        kind: Some(lsp::CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic]),
        edit: Some(lsp::WorkspaceEdit {
            changes: Some(changes),
            ..lsp::WorkspaceEdit::default()
        }),
        ..lsp::CodeAction::default()
    }
}

/// A link over `range` to the file at `target`.
pub fn document_link(index: &LineIndex, range: TextRange, target: lsp::Uri) -> lsp::DocumentLink {
    lsp::DocumentLink {
        range: index.range(range),
        target: Some(target),
        tooltip: None,
        data: None,
    }
}

/// A highlight over `range`: of a definition if `write`, else of a use.
pub fn document_highlight(
    index: &LineIndex,
    range: TextRange,
    write: bool,
) -> lsp::DocumentHighlight {
    lsp::DocumentHighlight {
        range: index.range(range),
        kind: Some(if write {
            lsp::DocumentHighlightKind::WRITE
        } else {
            lsp::DocumentHighlightKind::READ
        }),
    }
}

pub fn completion_kind(kind: CompletionKind) -> lsp::CompletionItemKind {
    match kind {
        CompletionKind::Keyword => lsp::CompletionItemKind::KEYWORD,
        CompletionKind::Function => lsp::CompletionItemKind::FUNCTION,
        CompletionKind::Region => lsp::CompletionItemKind::MODULE,
        CompletionKind::Section => lsp::CompletionItemKind::STRUCT,
        CompletionKind::Symbol => lsp::CompletionItemKind::VARIABLE,
        CompletionKind::Phdr => lsp::CompletionItemKind::ENUM_MEMBER,
        CompletionKind::Snippet => lsp::CompletionItemKind::SNIPPET,
    }
}

/// `item` as an LSP completion item. `word` is the range the item
/// replaces, the part of it typed so far (empty at the cursor if there is
/// none), so that a quote or a `.` typed already is not doubled;
/// `snippets` is whether the client supports snippets. Without snippets,
/// an item with a snippet inserts its label.
pub fn completion_item(
    item: analysis::CompletionItem,
    word: lsp::Range,
    snippets: bool,
) -> lsp::CompletionItem {
    // A keyword with several forms has one line for each.
    let detail = item
        .detail
        .map(|d| d.lines().collect::<Vec<_>>().join(" | "));
    let mut out = lsp::CompletionItem {
        kind: Some(completion_kind(item.kind)),
        detail,
        ..lsp::CompletionItem::default()
    };
    let snippet_format = snippets.then_some(lsp::InsertTextFormat::SNIPPET);
    // An edit for every item, as a client left to its own idea of the word
    // typed so far may keep a `.` or `/` of it, turning `.` into `..text`.
    let new_text = match item.insert_snippet {
        Some(snippet) if snippet.starts_with('"') => {
            let quoted = format!("\"{}\"", item.label);
            out.insert_text_format = snippet_format;
            // Matched against the replaced word, which may start with `"`.
            out.filter_text = Some(quoted.clone());
            if snippets {
                snippet
            } else {
                quoted
            }
        }
        Some(snippet) if snippets => {
            out.insert_text_format = snippet_format;
            snippet
        }
        _ => item.label.clone(),
    };
    out.text_edit = Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit::new(
        word, new_text,
    )));
    out.label = item.label;
    out
}

/// `help` as LSP signature help, with its one signature active. The active
/// parameter is the last one when more arguments are written than the
/// signature has. When `label_offset_support` is `false`, parameter labels are
/// emitted as simple strings instead of UTF-16 offset pairs.
pub fn signature_help(
    help: analysis::SignatureHelp,
    label_offset_support: bool,
) -> lsp::SignatureHelp {
    // Offsets in a label count UTF-16 units, whatever the position encoding.
    let units = |offset: analysis::TextSize| {
        let end = usize::from(offset).min(help.label.len());
        let slice = help.label.get(..end).unwrap_or(&help.label);
        PositionEncoding::Utf16.width(slice)
    };
    let parameters: Vec<lsp::ParameterInformation> = help
        .params
        .iter()
        .map(|range| {
            let label = if label_offset_support {
                lsp::ParameterLabel::LabelOffsets([units(range.start()), units(range.end())])
            } else {
                let slice = help
                    .label
                    .get(usize::from(range.start())..usize::from(range.end()))
                    .unwrap_or_default();
                lsp::ParameterLabel::Simple(slice.to_string())
            };
            lsp::ParameterInformation {
                label,
                documentation: None,
            }
        })
        .collect();
    let last = (parameters.len() as u32).checked_sub(1);
    let active = last.map(|last| help.active_param.min(last));
    lsp::SignatureHelp {
        signatures: vec![lsp::SignatureInformation {
            label: help.label,
            documentation: Some(lsp::Documentation::MarkupContent(markdown(help.doc))),
            parameters: Some(parameters),
            active_parameter: active,
        }],
        active_signature: Some(0),
        active_parameter: active,
    }
}

fn markdown(value: String) -> lsp::MarkupContent {
    lsp::MarkupContent {
        kind: lsp::MarkupKind::Markdown,
        value,
    }
}

pub fn hover(index: &LineIndex, hover: analysis::HoverResult) -> lsp::Hover {
    lsp::Hover {
        contents: lsp::HoverContents::Markup(markdown(hover.markdown)),
        range: Some(index.range(hover.range)),
    }
}

pub fn symbol_kind(kind: SymbolKind) -> lsp::SymbolKind {
    match kind {
        SymbolKind::Region => lsp::SymbolKind::MODULE,
        SymbolKind::Section => lsp::SymbolKind::STRUCT,
        SymbolKind::Symbol => lsp::SymbolKind::VARIABLE,
        SymbolKind::Phdr => lsp::SymbolKind::ENUM_MEMBER,
        SymbolKind::VersionNode => lsp::SymbolKind::PACKAGE,
        SymbolKind::Block => lsp::SymbolKind::NAMESPACE,
    }
}

#[allow(deprecated)] // `DocumentSymbol::deprecated` must be given.
pub fn document_symbol(index: &LineIndex, symbol: analysis::DocumentSymbol) -> lsp::DocumentSymbol {
    let children: Vec<_> = symbol
        .children
        .into_iter()
        .map(|child| document_symbol(index, child))
        .collect();
    lsp::DocumentSymbol {
        name: symbol.name,
        detail: None,
        kind: symbol_kind(symbol.kind),
        tags: None,
        deprecated: None,
        range: index.range(symbol.range),
        selection_range: index.range(symbol.selection_range),
        children: (!children.is_empty()).then_some(children),
    }
}

/// Flattens hierarchical document symbols into [`lsp::SymbolInformation`]
/// entries with `container_name` set for nested symbols.
pub fn document_symbols_flat(
    index: &LineIndex,
    uri: &lsp::Uri,
    symbols: Vec<analysis::DocumentSymbol>,
) -> Vec<lsp::SymbolInformation> {
    fn push(
        index: &LineIndex,
        uri: &lsp::Uri,
        container_name: Option<&str>,
        symbols: Vec<analysis::DocumentSymbol>,
        out: &mut Vec<lsp::SymbolInformation>,
    ) {
        for symbol in symbols {
            let name = symbol.name;
            #[allow(deprecated)] // `SymbolInformation::deprecated` must be given.
            out.push(lsp::SymbolInformation {
                name: name.clone(),
                kind: symbol_kind(symbol.kind),
                tags: None,
                deprecated: None,
                location: lsp::Location::new(uri.clone(), index.range(symbol.range)),
                container_name: container_name.map(str::to_string),
            });
            push(index, uri, Some(&name), symbol.children, out);
        }
    }
    let mut out = Vec::new();
    push(index, uri, None, symbols, &mut out);
    out
}

/// `ranges` as folds of whole lines; those that do not span several lines
/// are left out. A client folds all of the last line of a fold, so when
/// code follows the end of a range on its line, as in `} > FLASH`, that
/// line is left out of the fold to keep the code shown.
pub fn folding_ranges(index: &LineIndex, ranges: Vec<TextRange>) -> Vec<lsp::FoldingRange> {
    let text = index.text();
    ranges
        .into_iter()
        .filter_map(|range| {
            let start_line = index.position(range.start()).line;
            let mut end_line = index.position(range.end()).line;
            let rest_of_line = text[usize::from(range.end())..]
                .split(['\n', '\r'])
                .next()
                .unwrap_or_default();
            if !rest_of_line.trim().is_empty() {
                end_line = end_line.saturating_sub(1);
            }
            if end_line <= start_line {
                return None;
            }
            let is_comment = text[range].starts_with("/*");
            Some(lsp::FoldingRange {
                start_line,
                end_line,
                kind: is_comment.then_some(lsp::FoldingRangeKind::Comment),
                ..lsp::FoldingRange::default()
            })
        })
        .collect()
}

/// The token types of the legend, in the order of [`TokenType`], so that
/// `ty as u32` is the index of `ty` in the legend.
pub const TOKEN_TYPES: [TokenType; 10] = [
    TokenType::Keyword,
    TokenType::Function,
    TokenType::Region,
    TokenType::Section,
    TokenType::Symbol,
    TokenType::Number,
    TokenType::String,
    TokenType::Comment,
    TokenType::Operator,
    TokenType::Phdr,
];

pub fn token_type_name(ty: TokenType) -> lsp::SemanticTokenType {
    match ty {
        TokenType::Keyword => lsp::SemanticTokenType::KEYWORD,
        TokenType::Function => lsp::SemanticTokenType::FUNCTION,
        TokenType::Region => lsp::SemanticTokenType::new("region"),
        TokenType::Section => lsp::SemanticTokenType::new("section"),
        TokenType::Symbol => lsp::SemanticTokenType::VARIABLE,
        TokenType::Number => lsp::SemanticTokenType::NUMBER,
        TokenType::String => lsp::SemanticTokenType::STRING,
        TokenType::Comment => lsp::SemanticTokenType::COMMENT,
        TokenType::Operator => lsp::SemanticTokenType::OPERATOR,
        TokenType::Phdr => lsp::SemanticTokenType::new("phdr"),
    }
}

pub fn semantic_tokens_legend() -> lsp::SemanticTokensLegend {
    lsp::SemanticTokensLegend {
        token_types: TOKEN_TYPES.into_iter().map(token_type_name).collect(),
        token_modifiers: Vec::new(),
    }
}

/// `tokens`, in the relative encoding of LSP: each token's line and start are
/// given relative to the previous token's. Tokens spanning multiple lines are
/// split along `index` line boundaries, and any out-of-order or overlapping
/// range is skipped defensively.
pub fn semantic_tokens(
    index: &LineIndex,
    tokens: Vec<(TextRange, TokenType)>,
) -> Vec<lsp::SemanticToken> {
    let mut previous = lsp::Position::new(0, 0);
    let mut previous_end = lsp::Position::new(0, 0);
    let mut out = Vec::with_capacity(tokens.len());
    for (range, ty) in tokens {
        for segment in index.split_lines(range) {
            let length = index.width(segment);
            if length == 0 {
                continue;
            }
            let start = index.position(segment.start());
            let Some(delta_line) = start.line.checked_sub(previous.line) else {
                continue;
            };
            if delta_line == 0 && start.character < previous_end.character {
                continue;
            }
            let delta_start = if delta_line == 0 {
                let Some(delta) = start.character.checked_sub(previous.character) else {
                    continue;
                };
                delta
            } else {
                start.character
            };
            out.push(lsp::SemanticToken {
                delta_line,
                delta_start,
                length,
                token_type: ty as u32,
                token_modifiers_bitset: 0,
            });
            previous = start;
            previous_end = lsp::Position::new(start.line, start.character.saturating_add(length));
        }
    }
    out
}

pub fn inlay_hint(index: &LineIndex, hint: analysis::InlayHint) -> lsp::InlayHint {
    lsp::InlayHint {
        position: index.position(hint.offset),
        label: lsp::InlayHintLabel::String(hint.label),
        kind: None,
        text_edits: None,
        tooltip: None,
        padding_left: Some(true),
        padding_right: None,
        data: None,
    }
}

/// The edits that turn the text of `index` into `formatted`: one that
/// replaces the whole text if it changes, none otherwise.
pub fn formatting(index: &LineIndex, formatted: Option<String>) -> Vec<lsp::TextEdit> {
    match formatted {
        Some(formatted) if formatted != index.text() => {
            let whole = TextRange::up_to(analysis::TextSize::of(index.text()));
            vec![lsp::TextEdit::new(index.range(whole), formatted)]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use analysis::{CompletionItem, TextSize};
    use lsp::{Position, Range};

    use super::*;
    use crate::line_index::PositionEncoding;

    fn text_range(start: u32, end: u32) -> TextRange {
        TextRange::new(TextSize::from(start), TextSize::from(end))
    }

    fn range(start: (u32, u32), end: (u32, u32)) -> Range {
        Range::new(Position::new(start.0, start.1), Position::new(end.0, end.1))
    }

    /// The range of the first occurrence of `needle` in `text`.
    fn find(text: &str, needle: &str) -> TextRange {
        let start = TextSize::try_from(text.find(needle).unwrap()).unwrap();
        TextRange::at(start, TextSize::of(needle))
    }

    #[test]
    fn diagnostics_keep_severity_code_and_source() {
        let text = "SECTIONS\n{\n    .text : { } >FLSH\n}\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let cases = [
            (Severity::Error, lsp::DiagnosticSeverity::ERROR),
            (Severity::Warning, lsp::DiagnosticSeverity::WARNING),
        ];
        for (severity, expected) in cases {
            let converted = diagnostic(
                &index,
                analysis::Diagnostic {
                    range: find(text, "FLSH"),
                    severity,
                    code: "undefined-region",
                    message: "region `FLSH` is not defined".to_string(),
                },
            );
            assert_eq!(converted.range, range((2, 17), (2, 21)));
            assert_eq!(converted.severity, Some(expected));
            assert_eq!(
                converted.code,
                Some(lsp::NumberOrString::String("undefined-region".to_string()))
            );
            assert_eq!(converted.source.as_deref(), Some("linkerscript"));
            assert_eq!(converted.message, "region `FLSH` is not defined");
        }
    }

    #[test]
    fn completion_kinds() {
        let cases = [
            (CompletionKind::Keyword, lsp::CompletionItemKind::KEYWORD),
            (CompletionKind::Function, lsp::CompletionItemKind::FUNCTION),
            (CompletionKind::Region, lsp::CompletionItemKind::MODULE),
            (CompletionKind::Section, lsp::CompletionItemKind::STRUCT),
            (CompletionKind::Symbol, lsp::CompletionItemKind::VARIABLE),
            (CompletionKind::Phdr, lsp::CompletionItemKind::ENUM_MEMBER),
            (CompletionKind::Snippet, lsp::CompletionItemKind::SNIPPET),
        ];
        for (kind, expected) in cases {
            assert_eq!(completion_kind(kind), expected, "{kind:?}");
        }
    }

    #[test]
    fn completion_detail_joins_the_forms() {
        let item = CompletionItem {
            label: "ALIGN".to_string(),
            kind: CompletionKind::Function,
            detail: Some("ALIGN(align)\nALIGN(exp, align)".to_string()),
            insert_snippet: None,
        };
        let converted = completion_item(item, Range::default(), true);
        assert_eq!(converted.label, "ALIGN");
        assert_eq!(converted.kind, Some(lsp::CompletionItemKind::FUNCTION));
        assert_eq!(
            converted.detail.as_deref(),
            Some("ALIGN(align) | ALIGN(exp, align)")
        );
        assert_eq!(converted.insert_text, None);
        assert_eq!(converted.insert_text_format, None);
        assert_eq!(
            converted.text_edit,
            Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit::new(
                Range::default(),
                "ALIGN".to_string()
            )))
        );
    }

    #[test]
    fn completion_snippets_only_when_the_client_supports_them() {
        let item = CompletionItem {
            label: "SECTIONS".to_string(),
            kind: CompletionKind::Snippet,
            detail: None,
            insert_snippet: Some("SECTIONS\n{\n\t$0\n}".to_string()),
        };
        let edit = |text: &str| {
            Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit::new(
                Range::default(),
                text.to_string(),
            )))
        };
        let with = completion_item(item.clone(), Range::default(), true);
        assert_eq!(with.text_edit, edit("SECTIONS\n{\n\t$0\n}"));
        assert_eq!(
            with.insert_text_format,
            Some(lsp::InsertTextFormat::SNIPPET)
        );
        assert_eq!(with.insert_text, None);

        let without = completion_item(item, Range::default(), false);
        assert_eq!(without.label, "SECTIONS");
        assert_eq!(without.text_edit, edit("SECTIONS"));
        assert_eq!(without.insert_text, None);
        assert_eq!(without.insert_text_format, None);
    }

    #[test]
    fn completion_quoted_names_replace_the_word() {
        let word = range((3, 6), (3, 9));
        let item = CompletionItem {
            label: "a$b RAM".to_string(),
            kind: CompletionKind::Region,
            detail: None,
            insert_snippet: Some("\"a\\$b RAM\"".to_string()),
        };
        let with = completion_item(item.clone(), word, true);
        assert_eq!(
            with.text_edit,
            Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit::new(
                word,
                "\"a\\$b RAM\"".to_string()
            )))
        );
        assert_eq!(
            with.insert_text_format,
            Some(lsp::InsertTextFormat::SNIPPET)
        );
        assert_eq!(with.filter_text.as_deref(), Some("\"a$b RAM\""));
        assert_eq!(with.insert_text, None);

        let without = completion_item(item, word, false);
        assert_eq!(
            without.text_edit,
            Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit::new(
                word,
                "\"a$b RAM\"".to_string()
            )))
        );
        assert_eq!(without.insert_text_format, None);
        assert_eq!(without.filter_text.as_deref(), Some("\"a$b RAM\""));
    }

    #[test]
    fn signature_help_clamps_the_active_parameter() {
        let help = analysis::SignatureHelp {
            label: "ALIGN(exp, align)".to_string(),
            params: vec![text_range(6, 9), text_range(11, 16)],
            active_param: 5,
            doc: "Rounds up `exp`.".to_string(),
        };
        let converted = signature_help(help, true);
        assert_eq!(converted.active_signature, Some(0));
        assert_eq!(converted.active_parameter, Some(1));
        let [signature] = &converted.signatures[..] else {
            panic!("one signature expected: {converted:?}");
        };
        assert_eq!(signature.label, "ALIGN(exp, align)");
        assert_eq!(signature.active_parameter, Some(1));
        assert_eq!(
            signature.documentation,
            Some(lsp::Documentation::MarkupContent(lsp::MarkupContent {
                kind: lsp::MarkupKind::Markdown,
                value: "Rounds up `exp`.".to_string(),
            }))
        );
        let labels: Vec<_> = signature
            .parameters
            .iter()
            .flatten()
            .map(|p| p.label.clone())
            .collect();
        assert_eq!(
            labels,
            [
                lsp::ParameterLabel::LabelOffsets([6, 9]),
                lsp::ParameterLabel::LabelOffsets([11, 16]),
            ]
        );
    }

    #[test]
    fn signature_help_falls_back_to_simple_labels() {
        let help = analysis::SignatureHelp {
            label: "ALIGN(exp, align)".to_string(),
            params: vec![text_range(6, 9), text_range(11, 16)],
            active_param: 1,
            doc: "Rounds up `exp`.".to_string(),
        };
        let converted = signature_help(help, false);
        let labels: Vec<_> = converted.signatures[0]
            .parameters
            .iter()
            .flatten()
            .map(|p| p.label.clone())
            .collect();
        assert_eq!(
            labels,
            [
                lsp::ParameterLabel::Simple("exp".to_string()),
                lsp::ParameterLabel::Simple("align".to_string()),
            ]
        );
    }

    #[test]
    fn signature_help_offsets_count_utf16_units() {
        // `ğ` is 2 bytes and 1 UTF-16 unit.
        let label = "F(ğ, x)";
        let help = analysis::SignatureHelp {
            label: label.to_string(),
            params: vec![find(label, "ğ"), find(label, "x")],
            active_param: 0,
            doc: String::new(),
        };
        let converted = signature_help(help, true);
        let labels: Vec<_> = converted.signatures[0]
            .parameters
            .iter()
            .flatten()
            .map(|p| p.label.clone())
            .collect();
        assert_eq!(
            labels,
            [
                lsp::ParameterLabel::LabelOffsets([2, 3]),
                lsp::ParameterLabel::LabelOffsets([5, 6]),
            ]
        );
        assert_eq!(converted.active_parameter, Some(0));
    }

    #[test]
    fn signature_help_without_parameters_has_no_active_one() {
        let help = analysis::SignatureHelp {
            label: "CONSTRUCTORS".to_string(),
            params: Vec::new(),
            active_param: 0,
            doc: String::new(),
        };
        let converted = signature_help(help, true);
        assert_eq!(converted.active_parameter, None);
        assert_eq!(converted.signatures[0].active_parameter, None);
    }

    #[test]
    fn hover_is_markdown_over_its_range() {
        let text = "/* 🙂 */ KEEP";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let converted = hover(
            &index,
            analysis::HoverResult {
                range: find(text, "KEEP"),
                markdown: "**KEEP**".to_string(),
            },
        );
        assert_eq!(converted.range, Some(range((0, 9), (0, 13))));
        assert_eq!(
            converted.contents,
            lsp::HoverContents::Markup(lsp::MarkupContent {
                kind: lsp::MarkupKind::Markdown,
                value: "**KEEP**".to_string(),
            })
        );
    }

    #[test]
    fn symbol_kinds() {
        let cases = [
            (SymbolKind::Region, lsp::SymbolKind::MODULE),
            (SymbolKind::Section, lsp::SymbolKind::STRUCT),
            (SymbolKind::Symbol, lsp::SymbolKind::VARIABLE),
            (SymbolKind::Phdr, lsp::SymbolKind::ENUM_MEMBER),
            (SymbolKind::VersionNode, lsp::SymbolKind::PACKAGE),
            (SymbolKind::Block, lsp::SymbolKind::NAMESPACE),
        ];
        for (kind, expected) in cases {
            assert_eq!(symbol_kind(kind), expected, "{kind:?}");
        }
    }

    #[test]
    fn document_symbols_keep_their_children() {
        let text = "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 4K\n}\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let region = analysis::DocumentSymbol {
            name: "RAM".to_string(),
            kind: SymbolKind::Region,
            range: find(text, "RAM : ORIGIN = 0, LENGTH = 4K"),
            selection_range: find(text, "RAM"),
            children: Vec::new(),
        };
        let block = analysis::DocumentSymbol {
            name: "MEMORY".to_string(),
            kind: SymbolKind::Block,
            range: TextRange::up_to(TextSize::of(text.trim_end())),
            selection_range: find(text, "MEMORY"),
            children: vec![region],
        };
        let converted = document_symbol(&index, block);
        assert_eq!(converted.name, "MEMORY");
        assert_eq!(converted.kind, lsp::SymbolKind::NAMESPACE);
        assert_eq!(converted.range, range((0, 0), (3, 1)));
        assert_eq!(converted.selection_range, range((0, 0), (0, 6)));
        let children = converted.children.expect("children");
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].name, "RAM");
        assert_eq!(children[0].kind, lsp::SymbolKind::MODULE);
        assert_eq!(children[0].range, range((2, 4), (2, 33)));
        assert_eq!(children[0].selection_range, range((2, 4), (2, 7)));
        assert_eq!(children[0].children, None);
    }

    #[test]
    fn folding_ranges_are_whole_lines() {
        let text = "\
SECTIONS
{
    .text : { *(.text) }
    .data :
    {
        *(.data)
    } > RAM
}
/* a
   b */
";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let sections_start = TextSize::try_from(text.find("{\n    .text").unwrap()).unwrap();
        let sections_end = TextSize::try_from(text.find("}\n/*").unwrap() + 1).unwrap();
        let data_start = TextSize::try_from(text.find("{\n        *(.data)").unwrap()).unwrap();
        let data_end = TextSize::try_from(text.find("} > RAM").unwrap() + 1).unwrap();
        let ranges = vec![
            TextRange::new(sections_start, sections_end),
            find(text, "{ *(.text) }"),
            TextRange::new(data_start, data_end),
            find(text, "/* a\n   b */"),
        ];
        let folds: Vec<_> = folding_ranges(&index, ranges)
            .into_iter()
            .map(|f| (f.start_line, f.end_line, f.kind))
            .collect();
        assert_eq!(
            folds,
            [
                (1, 7, None),
                // The line of `} > RAM` stays shown.
                (4, 5, None),
                (8, 9, Some(lsp::FoldingRangeKind::Comment)),
            ]
        );
    }

    #[test]
    fn folding_drops_ranges_left_on_one_line() {
        let text = "{ a\n} > R\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let ranges = vec![TextRange::new(TextSize::from(0), TextSize::from(5))];
        assert_eq!(folding_ranges(&index, ranges), []);
    }

    #[test]
    fn legend_follows_token_types() {
        for (i, ty) in TOKEN_TYPES.into_iter().enumerate() {
            assert_eq!(ty as usize, i, "{ty:?}");
        }
        let names: Vec<_> = semantic_tokens_legend()
            .token_types
            .iter()
            .map(|t| t.as_str().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "keyword", "function", "region", "section", "variable", "number", "string",
                "comment", "operator", "phdr",
            ]
        );
        assert_eq!(token_type_name(TokenType::Symbol).as_str(), "variable");
    }

    #[test]
    fn semantic_tokens_are_relative() {
        let text = "SECTIONS\n{\n    /* 🙂 */ .text : { }\n}\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let tokens = vec![
            (find(text, "SECTIONS"), TokenType::Keyword),
            (find(text, "/* 🙂 */"), TokenType::Comment),
            (find(text, ".text"), TokenType::Section),
            (find(text, ":"), TokenType::Operator),
        ];
        let data: Vec<_> = semantic_tokens(&index, tokens)
            .into_iter()
            .map(|t| {
                (
                    t.delta_line,
                    t.delta_start,
                    t.length,
                    t.token_type,
                    t.token_modifiers_bitset,
                )
            })
            .collect();
        assert_eq!(
            data,
            [
                (0, 0, 8, TokenType::Keyword as u32, 0),
                (2, 4, 8, TokenType::Comment as u32, 0),
                (0, 9, 5, TokenType::Section as u32, 0),
                (0, 6, 1, TokenType::Operator as u32, 0),
            ]
        );
        let utf8 = LineIndex::new(text, PositionEncoding::Utf8);
        let data: Vec<_> =
            semantic_tokens(&utf8, vec![(find(text, "/* 🙂 */"), TokenType::Comment)])
                .into_iter()
                .map(|t| (t.delta_line, t.delta_start, t.length))
                .collect();
        assert_eq!(data, [(2, 4, 10)]);
    }

    #[test]
    fn inlay_hints_are_padded_labels() {
        let text = "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 4K\n}\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let hint = analysis::InlayHint {
            offset: find(text, "4K").end(),
            label: "ends at 0x1000".to_string(),
        };
        let converted = inlay_hint(&index, hint);
        assert_eq!(converted.position, Position::new(2, 33));
        assert!(
            matches!(&converted.label, lsp::InlayHintLabel::String(l) if l == "ends at 0x1000"),
            "{:?}",
            converted.label
        );
        assert_eq!(converted.padding_left, Some(true));
    }

    #[test]
    fn formatting_replaces_the_whole_text_when_it_changes() {
        let text = "SECTIONS{\n.text:{}}\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let formatted = "SECTIONS\n{\n    .text : { }\n}\n".to_string();
        assert_eq!(
            formatting(&index, Some(formatted.clone())),
            [lsp::TextEdit::new(range((0, 0), (2, 0)), formatted)]
        );
        assert_eq!(formatting(&index, Some(text.to_string())), []);
        assert_eq!(formatting(&index, None), []);
    }

    #[test]
    fn flat_document_symbols_preserve_container_names() {
        let text = "MEMORY\n{\n    RAM : ORIGIN = 0, LENGTH = 4K\n}\n";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let uri: lsp::Uri = "file:///project/main.ld".parse().unwrap();
        let region = analysis::DocumentSymbol {
            name: "RAM".to_string(),
            kind: SymbolKind::Region,
            range: find(text, "RAM : ORIGIN = 0, LENGTH = 4K"),
            selection_range: find(text, "RAM"),
            children: Vec::new(),
        };
        let block = analysis::DocumentSymbol {
            name: "MEMORY".to_string(),
            kind: SymbolKind::Block,
            range: TextRange::up_to(TextSize::of(text.trim_end())),
            selection_range: find(text, "MEMORY"),
            children: vec![region],
        };
        let flat = document_symbols_flat(&index, &uri, vec![block]);
        assert_eq!(flat.len(), 2);
        assert_eq!(flat[0].name, "MEMORY");
        assert_eq!(flat[0].kind, lsp::SymbolKind::NAMESPACE);
        assert_eq!(flat[0].container_name, None);
        assert_eq!(
            flat[0].location,
            lsp::Location::new(uri.clone(), range((0, 0), (3, 1)))
        );
        assert_eq!(flat[1].name, "RAM");
        assert_eq!(flat[1].kind, lsp::SymbolKind::MODULE);
        assert_eq!(flat[1].container_name.as_deref(), Some("MEMORY"));
        assert_eq!(
            flat[1].location,
            lsp::Location::new(uri, range((2, 4), (2, 33)))
        );
    }

    #[test]
    fn semantic_tokens_splits_multiline_and_skips_unsorted_or_overlapping() {
        let text = "/* a\rb\r\nc */ SECTIONS";
        let index = LineIndex::new(text, PositionEncoding::Utf16);
        let comment = find(text, "/* a\rb\r\nc */");
        let sections = find(text, "SECTIONS");
        // Include an out-of-order token and an overlapping token after `SECTIONS`.
        let overlap = TextRange::new(
            sections.start() + TextSize::from(2),
            sections.start() + TextSize::from(5),
        );
        let out_of_order = find(text, "/* a");
        let data: Vec<_> = semantic_tokens(
            &index,
            vec![
                (comment, TokenType::Comment),
                (sections, TokenType::Keyword),
                (overlap, TokenType::Symbol),
                (out_of_order, TokenType::Comment),
            ],
        )
        .into_iter()
        .map(|t| (t.delta_line, t.delta_start, t.length, t.token_type))
        .collect();
        assert_eq!(
            data,
            [
                (0, 0, 4, TokenType::Comment as u32),
                (1, 0, 1, TokenType::Comment as u32),
                (1, 0, 4, TokenType::Comment as u32),
                (0, 5, 8, TokenType::Keyword as u32),
            ]
        );
    }
}
