; Indentation for Linker Script (Zed).
; Adapted from tree-sitter-linkerscript by amaanq (MIT).

(sections_command "{" @start "}" @end) @indent
(output_section "{" @start "}" @end) @indent
(overlay_command "{" @start "}" @end) @indent
(memory_command "{" @start "}" @end) @indent
(phdrs_command "{" @start "}" @end) @indent

(argument_list "(" @start ")" @end) @indent
(parenthesized_expression "(" @start ")" @end) @indent
(input_section "(" @start ")" @end) @indent
(keep_command "(" @start ")" @end) @indent
(provide_command "(" @start ")" @end) @indent
(assert_command "(" @start ")" @end) @indent
(load_memory_address "(" @start ")" @end) @indent
(entry_command "(" @start ")" @end) @indent
