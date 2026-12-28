/* expect-warning: glued-operator */
/* After a name, ld reads `/` as part of it, so no comment opens here:
   `y/ * c * /` is a syntax error. */
y = 8;
x = y/* c */;
