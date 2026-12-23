/* Input section descriptions in a quoted /DISCARD/, which GNU ld 2.42
   discards as it does with the bare name (map: /DISCARD/ *(.data)). */
SECTIONS { .text : { *(.text) } "/DISCARD/" : { *(.data) LINKER_VERSION } }
