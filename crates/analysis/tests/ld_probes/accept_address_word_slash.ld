/* GNU ld 2.42 reads the first word of an output section's address as it
   reads names in commands, also where it starts with `/`: `/b-2` is the
   symbol defined here. */
"/b-2" = 0x1000;
SECTIONS { .text /b-2 : { *(.text) } }
