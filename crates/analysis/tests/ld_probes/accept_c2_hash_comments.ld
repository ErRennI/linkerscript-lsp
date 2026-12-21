# 1 "link.ld.S"
# 1 "<built-in>"
# 1 "<command-line>"
# 1 "link.ld.S"
x = 1 + # 2 junk ) (
    3;
SECTIONS # a comment after a keyword
{
    .text#name ends at the hash
        : { *(.te#xt
        ) *(.text) } # trailing comment
}
