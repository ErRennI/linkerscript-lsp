"SECTION" = 9;
"with a space" = "also with a space" + 10;
"also with a space" = 1;
PROVIDE("qux" = 1);
HIDDEN("h" = 2);
q = qux + "SECTION";
SECTIONS
{
    "foo" = 1;
    .text : { "bar" = .; *(.text) "baz" = 2; "baz" += 2; PROVIDE_HIDDEN("p h" = 1); }
}
