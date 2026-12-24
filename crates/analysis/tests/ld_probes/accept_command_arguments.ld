/* GNU ld's grammar for the arguments of commands: each of these links. A
   comma written right after a name that ld reads in its SCRIPT state is
   part of the name; the commas of a list stand where its grammar takes
   them. */
ENTRY(_start)
OUTPUT_FORMAT("elf64-x86-64", "elf64-x86-64", "elf64-x86-64")
OUTPUT_FORMAT(elf64-x86-64 ,elf64-x86-64 ,elf64-x86-64)
OUTPUT_ARCH(i386:x86-64)
EXTERN(a b , c)
EXTERN(a~b a/b)
NOCROSSREFS()
NOCROSSREFS(.text , .data ,)
NOCROSSREFS_TO(.text .data)
HLL()
SYSLIB(,x)
MEMORY { RAM : ORIGIN = 0, LENGTH = 1M }
REGION_ALIAS("A", RAM)
REGION_ALIAS(B ,RAM)
SECTIONS { .text : { *(.text) } > A  .data : { *(.data) } > B }
