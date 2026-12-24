/* GNU ld 2.42 reads the first word of an output section's address as in
   commands, where a `~` that starts a name is part of it: .a is at the
   symbol "~y/20" (0x1000), .b at "~y" / 20 (0x66); in parentheses ld
   reads an expression, the complement of y divided by 20 (map). */
y = 0x40000;
"~y" = 0x800;
"~y/20" = 0x1000;
SECTIONS
{
    .a ~y/20 : { *(.text) }
    .b ~y / 20 : { *(.data) }
    .c (~y / 20) + 0x7fffffffffffd000 : { *(.bss) }
}
