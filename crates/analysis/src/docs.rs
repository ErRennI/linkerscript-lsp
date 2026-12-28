//! Short documentation of the keywords of the linker script language:
//! commands, builtin functions, keywords of output section descriptions
//! and memory region attributes.

/// What kind of keyword a [`KeywordDoc`] describes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DocKind {
    /// A command or statement keyword, such as `ENTRY`, `MEMORY` or `PROVIDE`.
    Command,
    /// A builtin function of expressions, such as `ALIGN` or `ORIGIN`.
    Function,
    /// A keyword of output section descriptions, such as `KEEP`, `AT` or
    /// `NOLOAD`.
    SectionKeyword,
    /// A memory region attribute letter, or `!`.
    MemoryAttr,
}

/// The documentation of one keyword.
#[derive(Debug)]
pub struct KeywordDoc {
    /// The keyword as written. Memory attributes are listed by their lower
    /// case letter (GNU ld accepts either case) and only mean something
    /// inside a region's attribute list, so callers check the context.
    pub name: &'static str,
    pub kind: DocKind,
    /// How the keyword is written, one line per form when it has several,
    /// forms with fewer arguments first.
    pub signature: &'static str,
    /// The fewest arguments in parentheses it takes; 0 for a keyword
    /// written without parentheses.
    pub min_args: u8,
    /// The most arguments in parentheses it takes; `u8::MAX` for a list of
    /// any length.
    pub max_args: u8,
    /// One to three sentences, in the terms of the GNU ld manual.
    pub doc: &'static str,
}

/// The documentation of the keyword `name` (case-sensitive, as GNU ld
/// keywords are).
pub fn lookup(name: &str) -> Option<&'static KeywordDoc> {
    DOCS.iter().find(|d| d.name == name)
}

/// Every documented keyword, commands first, then functions, section
/// keywords and memory attributes.
pub fn all() -> &'static [KeywordDoc] {
    DOCS
}

const ANY: u8 = u8::MAX;

const fn doc(
    name: &'static str,
    kind: DocKind,
    signature: &'static str,
    (min_args, max_args): (u8, u8),
    doc: &'static str,
) -> KeywordDoc {
    KeywordDoc {
        name,
        kind,
        signature,
        min_args,
        max_args,
        doc,
    }
}

use DocKind::*;

static DOCS: &[KeywordDoc] = &[
    // Commands.
    doc(
        "ENTRY",
        Command,
        "ENTRY(symbol)",
        (1, 1),
        "Sets the entry point of the program, the first instruction to execute. \
         The `-e` command-line option takes precedence over it.",
    ),
    doc(
        "INCLUDE",
        Command,
        "INCLUDE filename",
        (0, 0),
        "Reads the linker script `filename` at this point, looking for it in the \
         current directory and in the `-L` search paths. It may appear at the top \
         level, in `MEMORY`, in `SECTIONS` and in an output section description, \
         and the file is read as part of that block.",
    ),
    doc(
        "INPUT",
        Command,
        "INPUT(file, file, ...)",
        (1, ANY),
        "Adds the files to the link, as if they were named on the command line. \
         `-lname` stands for the library `libname`, searched in the library paths.",
    ),
    doc(
        "GROUP",
        Command,
        "GROUP(file, file, ...)",
        (1, ANY),
        "Like `INPUT`, but the files should all be archives, and the linker goes \
         through them again as long as that resolves new undefined references.",
    ),
    doc(
        "AS_NEEDED",
        Command,
        "AS_NEEDED(file, file, ...)",
        (1, ANY),
        "Inside `INPUT` or `GROUP`, adds the shared libraries listed only if they \
         are actually needed, as with the `--as-needed` option.",
    ),
    doc(
        "OUTPUT",
        Command,
        "OUTPUT(filename)",
        (1, 1),
        "Names the output file, like the `-o filename` command-line option.",
    ),
    doc(
        "SEARCH_DIR",
        Command,
        "SEARCH_DIR(path)",
        (1, 1),
        "Adds `path` to the directories searched for archive libraries and linker \
         scripts, like the `-L path` command-line option.",
    ),
    doc(
        "STARTUP",
        Command,
        "STARTUP(filename)",
        (1, 1),
        "Like `INPUT`, but `filename` becomes the first input file of the link, as \
         if it came first on the command line.",
    ),
    doc(
        "OUTPUT_FORMAT",
        Command,
        "OUTPUT_FORMAT(bfdname)\nOUTPUT_FORMAT(default, big, little)",
        (1, 3),
        "Sets the BFD format of the output file, like the `--oformat` option. With \
         three names, the `-EB` and `-EL` options choose the big or little endian \
         one, and `default` is used otherwise.",
    ),
    doc(
        "OUTPUT_ARCH",
        Command,
        "OUTPUT_ARCH(bfdarch)",
        (1, 1),
        "Sets the machine architecture of the output file, such as `arm` or \
         `i386:x86-64`.",
    ),
    doc(
        "TARGET",
        Command,
        "TARGET(bfdname)",
        (1, 1),
        "Sets the BFD format used to read the input files that follow, like the \
         `-b bfdname` command-line option.",
    ),
    doc(
        "REGION_ALIAS",
        Command,
        "REGION_ALIAS(alias, region)",
        (2, 2),
        "Makes `alias` another name of the memory region `region`. Output sections \
         can then be placed in the alias while the memory map decides which region \
         it is.",
    ),
    doc(
        "EXTERN",
        Command,
        "EXTERN(symbol symbol ...)",
        (1, ANY),
        "Enters the symbols in the output as undefined, like the `-u` option, so \
         that the object files defining them are linked in.",
    ),
    doc(
        "FORCE_COMMON_ALLOCATION",
        Command,
        "FORCE_COMMON_ALLOCATION",
        (0, 0),
        "Allocates space for common symbols even in a relocatable link (`-r`), like \
         the `-d` option.",
    ),
    doc(
        "INHIBIT_COMMON_ALLOCATION",
        Command,
        "INHIBIT_COMMON_ALLOCATION",
        (0, 0),
        "Leaves common symbols unallocated even in a link that is not relocatable, \
         like the `--no-define-common` option.",
    ),
    doc(
        "FORCE_GROUP_ALLOCATION",
        Command,
        "FORCE_GROUP_ALLOCATION",
        (0, 0),
        "Places the members of section groups like ordinary input sections and \
         removes the groups, like the `--force-group-allocation` option.",
    ),
    doc(
        "INSERT",
        Command,
        "INSERT AFTER output_section\nINSERT BEFORE output_section",
        (0, 0),
        "Inserts the statements of this script after or before `output_section` of \
         the default linker script, which the script then adds to instead of \
         replacing it.",
    ),
    doc(
        "NOCROSSREFS",
        Command,
        "NOCROSSREFS(section section ...)",
        (1, ANY),
        "Makes it an error for code in one of the listed output sections to refer \
         to a symbol defined in another of them.",
    ),
    doc(
        "NOCROSSREFS_TO",
        Command,
        "NOCROSSREFS_TO(to_section from_section ...)",
        (1, ANY),
        "Makes it an error for code in any of the other listed output sections to \
         refer to a symbol defined in the first one.",
    ),
    doc(
        "LD_FEATURE",
        Command,
        "LD_FEATURE(string)",
        (1, 1),
        "Turns on a linker feature by name. With `SANE_EXPR`, absolute symbols and \
         numbers are plain numbers everywhere in the script.",
    ),
    doc(
        "MEMORY",
        Command,
        "MEMORY { name [(attr)] : ORIGIN = origin, LENGTH = len ... }",
        (0, 0),
        "Describes the blocks of memory of the target: their names, attributes, \
         start addresses and sizes. Output sections are placed in a region with \
         `>region`.",
    ),
    doc(
        "SECTIONS",
        Command,
        "SECTIONS { output section descriptions and statements }",
        (0, 0),
        "Describes how the input sections are mapped into output sections and where \
         the output sections are placed in memory.",
    ),
    doc(
        "PHDRS",
        Command,
        "PHDRS { name type [FILEHDR] [PHDRS] [AT(address)] [FLAGS(flags)] ; ... }",
        (0, 0),
        "Describes the ELF program headers (segments) of the output file. Output \
         sections are placed in a segment with `:name`.",
    ),
    doc(
        "VERSION",
        Command,
        "VERSION { tag { global: patterns; local: patterns; } [dependency] ; ... }",
        (0, 0),
        "Gives versions to the symbols of an ELF shared library, like a version \
         script given with the `--version-script` option.",
    ),
    doc(
        "PROVIDE",
        Command,
        "PROVIDE(symbol = expression)",
        (1, 1),
        "Defines `symbol` only if it is referenced but not defined by any input \
         file. An object file can thus override the value.",
    ),
    doc(
        "PROVIDE_HIDDEN",
        Command,
        "PROVIDE_HIDDEN(symbol = expression)",
        (1, 1),
        "Like `PROVIDE`, but the symbol is hidden and not exported from the output \
         file.",
    ),
    doc(
        "HIDDEN",
        Command,
        "HIDDEN(symbol = expression)",
        (1, 1),
        "Defines the symbol like a plain assignment, but hidden, so that it is not \
         exported from the output file.",
    ),
    doc(
        "AFTER",
        Command,
        "INSERT AFTER output_section",
        (0, 0),
        "Used with `INSERT` to place the preceding statements after `output_section` \
         of the default linker script.",
    ),
    doc(
        "BEFORE",
        Command,
        "INSERT BEFORE output_section",
        (0, 0),
        "Used with `INSERT` to place the preceding statements before `output_section` \
         of the default linker script.",
    ),
    doc(
        "FILEHDR",
        Command,
        "FILEHDR",
        (0, 0),
        "Includes the ELF file header in this `PHDRS` segment.",
    ),
    doc(
        "FLAGS",
        Command,
        "FLAGS(flags)",
        (1, 1),
        "Sets the `p_flags` field of a `PHDRS` segment to the numeric expression \
         `flags`.",
    ),
    doc(
        "o",
        Command,
        "o = origin",
        (0, 0),
        "Short form of `ORIGIN`: sets the start address of a `MEMORY` region, or \
         returns it as the first word of an output section's address.",
    ),
    doc(
        "org",
        Command,
        "org = origin",
        (0, 0),
        "Short form of `ORIGIN`: sets the start address of a `MEMORY` region, or \
         returns it as the first word of an output section's address.",
    ),
    doc(
        "len",
        Command,
        "len = length",
        (0, 0),
        "Short form of `LENGTH`: sets the length of a `MEMORY` region, or returns it \
         as the first word of an output section's address.",
    ),
    // Builtin functions.
    doc(
        "ABSOLUTE",
        Function,
        "ABSOLUTE(exp)",
        (1, 1),
        "Returns the absolute value of `exp`, as opposed to an offset from the start \
         of a section. It is mostly used to assign an absolute address to a symbol \
         inside an output section description.",
    ),
    doc(
        "ADDR",
        Function,
        "ADDR(section)",
        (1, 1),
        "Returns the address (VMA) of the output section `section`.",
    ),
    doc(
        "ALIGN",
        Function,
        "ALIGN(align)\nALIGN(exp, align)",
        (1, 2),
        "Returns the location counter, or `exp`, rounded up to the next multiple of \
         `align`, which must be a power of two. After an output section's `:`, \
         `ALIGN(align)` sets the alignment of the section.",
    ),
    doc(
        "ALIGNOF",
        Function,
        "ALIGNOF(section)",
        (1, 1),
        "Returns the alignment in bytes of the output section `section`, once it has \
         been allocated.",
    ),
    doc(
        "ASSERT",
        Function,
        "ASSERT(exp, message)",
        (2, 2),
        "Stops the link with the error `message` if `exp` is zero. It is a command \
         at the top level and in `SECTIONS`, and an expression that returns `exp` \
         in an assignment such as `. = ASSERT(...)`.",
    ),
    doc(
        "BLOCK",
        Function,
        "BLOCK(exp)",
        (1, 1),
        "An older name of `ALIGN(exp)`, kept for compatibility.",
    ),
    doc(
        "CONSTANT",
        Function,
        "CONSTANT(name)",
        (1, 1),
        "Returns a constant of the target: `MAXPAGESIZE`, its largest page size, or \
         `COMMONPAGESIZE`, its usual page size.",
    ),
    doc(
        "DATA_SEGMENT_ALIGN",
        Function,
        "DATA_SEGMENT_ALIGN(maxpagesize, commonpagesize)",
        (2, 2),
        "Returns the start address of the data segment, chosen so that it needs as \
         few `commonpagesize` pages as possible on a target whose largest page size \
         is `maxpagesize`. It is used together with `DATA_SEGMENT_END`.",
    ),
    doc(
        "DATA_SEGMENT_END",
        Function,
        "DATA_SEGMENT_END(exp)",
        (1, 1),
        "Marks the end of the data segment for the computation of \
         `DATA_SEGMENT_ALIGN`, and returns `exp`.",
    ),
    doc(
        "DATA_SEGMENT_RELRO_END",
        Function,
        "DATA_SEGMENT_RELRO_END(offset, exp)",
        (2, 2),
        "Marks the end of the `PT_GNU_RELRO` segment when the `-z relro` option is \
         given, so that `DATA_SEGMENT_ALIGN` can pad it to a page boundary. It \
         returns `exp`.",
    ),
    doc(
        "DEFINED",
        Function,
        "DEFINED(symbol)",
        (1, 1),
        "Returns 1 if `symbol` is already defined where `DEFINED` is evaluated, by \
         an input file or earlier in the script, and 0 otherwise.",
    ),
    doc(
        "LENGTH",
        Function,
        "LENGTH(memory)",
        (1, 1),
        "Returns the length of the memory region `memory`. In `MEMORY`, `LENGTH`, \
         `len` or `l` sets the length of a region.",
    ),
    doc(
        "LOADADDR",
        Function,
        "LOADADDR(section)",
        (1, 1),
        "Returns the load address (LMA) of the output section `section`.",
    ),
    doc(
        "LOG2CEIL",
        Function,
        "LOG2CEIL(exp)",
        (1, 1),
        "Returns the binary logarithm of `exp`, rounded up. `LOG2CEIL(0)` is 0.",
    ),
    doc(
        "MAX",
        Function,
        "MAX(exp1, exp2)",
        (2, 2),
        "Returns the larger of `exp1` and `exp2`.",
    ),
    doc(
        "MIN",
        Function,
        "MIN(exp1, exp2)",
        (2, 2),
        "Returns the smaller of `exp1` and `exp2`.",
    ),
    doc(
        "NEXT",
        Function,
        "NEXT(exp)",
        (1, 1),
        "Returns the next unallocated address that is a multiple of `exp`. Without \
         a `MEMORY` command that leaves gaps, it is the same as `ALIGN(exp)`.",
    ),
    doc(
        "ORIGIN",
        Function,
        "ORIGIN(memory)",
        (1, 1),
        "Returns the start address of the memory region `memory`. In `MEMORY`, \
         `ORIGIN`, `org` or `o` sets the start address of a region.",
    ),
    doc(
        "SEGMENT_START",
        Function,
        "SEGMENT_START(segment, default)",
        (2, 2),
        "Returns the base address of the segment named `segment`, such as \
         `text-segment`, as set by a `-T` option, or `default` if none sets it.",
    ),
    doc(
        "SIZEOF",
        Function,
        "SIZEOF(section)",
        (1, 1),
        "Returns the size in bytes of the output section `section`, once it has been \
         allocated.",
    ),
    doc(
        "SIZEOF_HEADERS",
        Function,
        "SIZEOF_HEADERS",
        (0, 0),
        "Returns the size in bytes of the headers of the output file. It is often \
         used to place the first section right after them.",
    ),
    // Keywords of output section descriptions.
    doc(
        "AT",
        SectionKeyword,
        "AT(lma)\nAT>region",
        (1, 1),
        "Sets the load address (LMA) of an output section or overlay: where it is \
         stored, as opposed to the address it runs at. `AT>region` puts the load \
         address in the memory region `region`.",
    ),
    doc(
        "SUBALIGN",
        SectionKeyword,
        "SUBALIGN(align)",
        (1, 1),
        "Aligns every input section of this output section to `align`, overriding \
         the alignment of the input sections.",
    ),
    doc(
        "ALIGN_WITH_INPUT",
        SectionKeyword,
        "ALIGN_WITH_INPUT",
        (0, 0),
        "Keeps the difference between the VMA and the LMA of this output section the \
         same as for the section before it.",
    ),
    doc(
        "ONLY_IF_RO",
        SectionKeyword,
        "ONLY_IF_RO",
        (0, 0),
        "Creates the output section only if all of its input sections are read-only.",
    ),
    doc(
        "ONLY_IF_RW",
        SectionKeyword,
        "ONLY_IF_RW",
        (0, 0),
        "Creates the output section only if all of its input sections are \
         read-write.",
    ),
    doc(
        "NOLOAD",
        SectionKeyword,
        "(NOLOAD)",
        (0, 0),
        "Makes the output section take up memory at run time without being loaded \
         from the output file.",
    ),
    doc(
        "READONLY",
        SectionKeyword,
        "(READONLY)\n(READONLY (TYPE = type))",
        (0, 0),
        "Marks the output section as read-only.",
    ),
    doc(
        "TYPE",
        SectionKeyword,
        "(TYPE = type)",
        (0, 0),
        "Sets the ELF section type of the output section, such as `SHT_PROGBITS` or \
         `SHT_NOTE`.",
    ),
    doc(
        "DSECT",
        SectionKeyword,
        "(DSECT)",
        (0, 0),
        "A section type kept for compatibility: the output section is not \
         allocatable, so it takes up no memory at run time.",
    ),
    doc(
        "COPY",
        SectionKeyword,
        "(COPY)",
        (0, 0),
        "A section type kept for compatibility: the output section is not \
         allocatable, so it takes up no memory at run time.",
    ),
    doc(
        "INFO",
        SectionKeyword,
        "(INFO)",
        (0, 0),
        "A section type kept for compatibility: the output section is not \
         allocatable, so it takes up no memory at run time.",
    ),
    doc(
        "OVERLAY",
        SectionKeyword,
        "OVERLAY [start] : [NOCROSSREFS] [AT(lma)] { section { ... } ... }\n(OVERLAY)",
        (0, 0),
        "Describes output sections that run at the same address but are loaded at \
         different ones, so that the program can copy in the one it needs. As a \
         section type, `(OVERLAY)` is kept for compatibility and makes the section \
         not allocatable.",
    ),
    doc(
        "BIND",
        SectionKeyword,
        "BIND(address)",
        (1, 1),
        "Sets the address of an output section to `address`, in the syntax of SunOS's \
         linker.",
    ),
    doc(
        "SPECIAL",
        SectionKeyword,
        "SPECIAL",
        (0, 0),
        "Keeps an output section as a special section even when it has no input \
         sections.",
    ),
    doc(
        "KEEP",
        SectionKeyword,
        "KEEP(input section description)",
        (1, 1),
        "Keeps the input sections it matches even when unused sections are removed \
         with the `--gc-sections` option.",
    ),
    doc(
        "SORT",
        SectionKeyword,
        "SORT(pattern)",
        (1, 1),
        "Another name of `SORT_BY_NAME`.",
    ),
    doc(
        "SORT_BY_NAME",
        SectionKeyword,
        "SORT_BY_NAME(pattern)",
        (1, 1),
        "Sorts the files or sections it matches by name, in ascending order.",
    ),
    doc(
        "SORT_BY_ALIGNMENT",
        SectionKeyword,
        "SORT_BY_ALIGNMENT(pattern)",
        (1, 1),
        "Sorts the sections it matches by alignment, largest first.",
    ),
    doc(
        "SORT_BY_INIT_PRIORITY",
        SectionKeyword,
        "SORT_BY_INIT_PRIORITY(pattern)",
        (1, 1),
        "Sorts the sections it matches by the init priority in their names, such as \
         65535 in `.init_array.65535`, in ascending order.",
    ),
    doc(
        "SORT_NONE",
        SectionKeyword,
        "SORT_NONE(pattern)",
        (1, 1),
        "Keeps the sections it matches in input order, even when the \
         `--sort-section` option is given.",
    ),
    doc(
        "REVERSE",
        SectionKeyword,
        "REVERSE(pattern)",
        (1, 1),
        "Reverses the order of the sections it matches, or of the sort it wraps.",
    ),
    doc(
        "EXCLUDE_FILE",
        SectionKeyword,
        "EXCLUDE_FILE(file ...)",
        (1, ANY),
        "Leaves the files it lists out of the input section pattern that follows it.",
    ),
    doc(
        "INPUT_SECTION_FLAGS",
        SectionKeyword,
        "INPUT_SECTION_FLAGS(flag & !flag ...)",
        (1, ANY),
        "Matches only input sections whose ELF section flags, such as `SHF_WRITE`, \
         are all set, and those after `!` all clear.",
    ),
    doc(
        "COMMON",
        SectionKeyword,
        "*(COMMON)",
        (0, 0),
        "Stands for the common symbols of the input files, which have no input \
         section of their own.",
    ),
    doc(
        "BYTE",
        SectionKeyword,
        "BYTE(exp)",
        (1, 1),
        "Stores the value of `exp` as one byte at this point of the output section.",
    ),
    doc(
        "SHORT",
        SectionKeyword,
        "SHORT(exp)",
        (1, 1),
        "Stores the value of `exp` as two bytes at this point of the output section.",
    ),
    doc(
        "LONG",
        SectionKeyword,
        "LONG(exp)",
        (1, 1),
        "Stores the value of `exp` as four bytes at this point of the output section.",
    ),
    doc(
        "QUAD",
        SectionKeyword,
        "QUAD(exp)",
        (1, 1),
        "Stores the value of `exp` as eight bytes at this point of the output \
         section.",
    ),
    doc(
        "SQUAD",
        SectionKeyword,
        "SQUAD(exp)",
        (1, 1),
        "Stores the value of `exp` as eight bytes at this point of the output \
         section. Where expressions are computed in 32 bits, the value is \
         sign-extended, while `QUAD` extends it with zeros.",
    ),
    doc(
        "FILL",
        SectionKeyword,
        "FILL(expression)",
        (1, 1),
        "Sets the fill pattern for the gaps in the rest of the current output \
         section.",
    ),
    doc(
        "CREATE_OBJECT_SYMBOLS",
        SectionKeyword,
        "CREATE_OBJECT_SYMBOLS",
        (0, 0),
        "Creates a symbol for each input file, named after the file, in the current \
         output section.",
    ),
    doc(
        "CONSTRUCTORS",
        SectionKeyword,
        "CONSTRUCTORS",
        (0, 0),
        "Places the C++ global constructor and destructor tables here, for object \
         formats that cannot keep them in sections of their own.",
    ),
    doc(
        "ASCIZ",
        SectionKeyword,
        "ASCIZ \"string\"",
        (0, 0),
        "Stores the null-terminated string `string` at this point of the output \
         section.",
    ),
    doc(
        "LINKER_VERSION",
        SectionKeyword,
        "LINKER_VERSION",
        (0, 0),
        "Stores the version string of the linker at this point of the output section.",
    ),
    doc(
        "/DISCARD/",
        SectionKeyword,
        "/DISCARD/ : { input section descriptions }",
        (0, 0),
        "A special output section: the input sections placed in it are left out of \
         the output file.",
    ),
    // Memory region attributes.
    doc(
        "r",
        MemoryAttr,
        "r",
        (0, 0),
        "Read-only sections that the script places in no region may go here.",
    ),
    doc(
        "w",
        MemoryAttr,
        "w",
        (0, 0),
        "Read/write sections that the script places in no region may go here.",
    ),
    doc(
        "x",
        MemoryAttr,
        "x",
        (0, 0),
        "Executable sections that the script places in no region may go here.",
    ),
    doc(
        "a",
        MemoryAttr,
        "a",
        (0, 0),
        "Allocatable sections that the script places in no region may go here.",
    ),
    doc(
        "i",
        MemoryAttr,
        "i",
        (0, 0),
        "Initialized sections that the script places in no region may go here.",
    ),
    doc(
        "l",
        MemoryAttr,
        "l",
        (0, 0),
        "The same as `i`: initialized sections that the script places in no region \
         may go here.",
    ),
    doc(
        "!",
        MemoryAttr,
        "!",
        (0, 0),
        "Inverts the attributes that follow it, so that sections having them do not \
         go in this region.",
    ),
];
