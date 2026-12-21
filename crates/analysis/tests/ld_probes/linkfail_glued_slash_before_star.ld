/* expect: glued-operator */
/* ld reads the symbol `y/` times 2, and fails with "undefined symbol
   `y/' referenced in expression". */
y = 8;
x = y/*2;
