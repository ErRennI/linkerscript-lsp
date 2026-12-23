/* expect: undefined-symbol */
/* GNU ld evaluates both sides of `||` and `&&`: `!DEFINED(x)` guards no
   use of `x` after it, and with no input that defines `x` the link fails
   with "undefined symbol `x' referenced in expression". */
SECTIONS { .text : { *(.text) } }
ASSERT(!DEFINED(x) || x > 0, "x must be positive");
