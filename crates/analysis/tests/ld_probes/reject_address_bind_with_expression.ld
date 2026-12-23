/* ld takes BIND(addr) as the whole address of an output section, which
   no operator follows: a syntax error. */
SECTIONS {
    .text BIND(0x4000) + 0x100 : { *(.text) }
}
