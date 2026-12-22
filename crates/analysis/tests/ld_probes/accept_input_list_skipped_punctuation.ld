/* In INPUT and GROUP lists GNU ld skips `;`, `{` and `}`, printing them,
   and reads the names after them as files. ld runs in this directory, so
   these name inputs/empty.txt, an empty linker script next to the probe. */
INPUT(inputs/empty.txt ; inputs/empty.txt)
INPUT(inputs/empty.txt;inputs/empty.txt;)
GROUP(inputs/empty.txt { inputs/empty.txt })
INPUT(AS_NEEDED(inputs/empty.txt ;) } inputs/empty.txt {)
