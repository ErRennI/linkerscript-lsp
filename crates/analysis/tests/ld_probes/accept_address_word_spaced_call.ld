/* With spaces around `+`, the address is a sum with a call. */
base = 0x100;
SECTIONS { .text base + ALIGN(16) : { *(.text) } }
