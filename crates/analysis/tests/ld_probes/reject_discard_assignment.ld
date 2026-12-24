/* GNU ld 2.42 makes no output section of /DISCARD/: an assignment in it
   stops it with "illegal use of `/DISCARD/' section", with nothing to
   discard as well. */
SECTIONS {
    .text : { *(.text) }
    /DISCARD/ : { *(.nothing) _discarded = .; }
}
