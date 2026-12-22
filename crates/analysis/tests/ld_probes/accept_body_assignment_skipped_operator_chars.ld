/* In a section body GNU ld skips `<`, `>`, `|` and `%`, warning "ignoring
   invalid character", and reads the `=` after them: each of these assigns
   to the name before it. */
a = 1;
b = 2;
SECTIONS
{
    .text : {
        *(.text)
        x1 >= 1;
        x2 > = 1;
        x3 <= 1 + 2;
        x4>= 1;
        x5 >> = 1;
        x6 % = 1;
        x7 | = 1;
        x8=a >= b;
        PROVIDE(x9 >= 1);
        PROVIDE_HIDDEN(x10 <= 1);
    }
}
