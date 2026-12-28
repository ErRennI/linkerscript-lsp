; Outline for Linker Script (Zed).
(entry_command
  "ENTRY" @context
  name: (symbol) @name) @item

(sections_command "SECTIONS" @name) @item

(output_section name: (symbol) @name) @item
(output_section "/DISCARD/" @name) @item

(overlay_command "OVERLAY" @name) @item

(memory_command "MEMORY" @name) @item
(memory_command name: (symbol) @name @item)

(phdrs_command "PHDRS" @name) @item
(phdrs_command name: (symbol) @name @item)
