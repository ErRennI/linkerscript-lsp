/* A quoted symbol starts the address of an output section or OVERLAY as
   a name does: GNU ld places `.text` at base - 2 and `.d` at start. */
base = 0x401000;
start = 0x600000;
SECTIONS
{
  .text "base"-2 : { *(.text) }
  .d "start" (NOLOAD) : { *(.bss) }
  OVERLAY "start" + 0x1000 : AT(0x8000) { .o { *(.data) } }
}
