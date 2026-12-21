/* expect: glued-operator */
/* ld fails with "undefined symbol `a~b' referenced in expression". */
a = 1;
b = 2;
x = a~b;
