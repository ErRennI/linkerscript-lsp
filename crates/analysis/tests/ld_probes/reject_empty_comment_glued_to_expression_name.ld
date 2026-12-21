/* After a name, ld reads `/` as part of it, so no comment opens here:
   `y/ * * /` is a syntax error. */
y = 8;
x = y/**/;
