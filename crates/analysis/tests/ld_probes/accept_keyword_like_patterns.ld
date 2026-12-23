/* Glued to more of a pattern, or quoted, a keyword of the WILD state of
   GNU ld is a pattern; `LINKER_VERSION` and `ASCIZ text` are statements. */
SECTIONS { .text : { *(.text KEEP* .KEEP "FILL" NOLOAD) LINKER_VERSION; ASCIZ "x" ASCIZ y } }
