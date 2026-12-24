/* `OUTPUT_FORMAT` takes one name or three: two are a syntax error. */
OUTPUT_FORMAT("elf64-x86-64", "elf64-x86-64")
SECTIONS { .text : { *(.text) } }
