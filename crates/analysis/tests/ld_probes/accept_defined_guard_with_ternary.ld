/* GNU ld evaluates only the branch of `?:` that is taken: `DEFINED(x)`
   guards the use of `x` in it, and the link succeeds without `x`. */
SECTIONS { .text : { *(.text) } }
ASSERT(DEFINED(x) ? x > 0 : 1, "x must be positive");
y = !DEFINED(x) ? 0 : x;
