/* Kernel image linker script in the style of a big 64-bit kernel. */

OUTPUT_ARCH(i386:x86-64)
OUTPUT_FORMAT("elf64-x86-64")
ENTRY(phys_startup_64)

jiffies = jiffies_64;

PHDRS {
	text PT_LOAD FLAGS(5);          /* R_E */
	data PT_LOAD FLAGS(6);          /* RW_ */
	percpu PT_LOAD FLAGS(6);        /* RW_ */
	init PT_LOAD FLAGS(7);          /* RWE */
	note PT_NOTE FLAGS(0);          /* ___ */
}

SECTIONS
{
	. = 0xffffffff81000000;
	phys_startup_64 = ABSOLUTE(startup_64 - 0xffffffff80000000);

	.text : AT(ADDR(.text) - 0xffffffff80000000) {
		_text = .;
		_stext = .;
		/* bootstrapping code */
		*(.head.text)
		*(.text .text.[0-9a-zA-Z_]*)
		__sched_text_start = .;
		*(.sched.text)
		__sched_text_end = .;
		*(.spinlock.text)
		*(.text..refcount)
		*(.fixup)
		*(.gnu.warning)
		. = ALIGN(4096);
		_etext = .;
	} :text = 0xcccc

	. = ALIGN(4096);
	.rodata : AT(ADDR(.rodata) - 0xffffffff80000000) {
		__start_rodata = .;
		*(.rodata) *(.rodata.*)
		. = ALIGN(8);
		__start___ex_table = .;
		KEEP(*(__ex_table))
		__stop___ex_table = .;
		__end_rodata = .;
	} :text

	.notes : AT(ADDR(.notes) - 0xffffffff80000000) {
		__start_notes = .;
		KEEP(*(.note.*))
		__stop_notes = .;
	} :text :note

	. = ALIGN(4096 * 2);
	.data : AT(ADDR(.data) - 0xffffffff80000000) {
		_sdata = .;
		*(.data..page_aligned)
		*(.data)
		*(.data.*)
		_edata = .;
	} :data

	. = ALIGN(4096);
	.init.begin : AT(ADDR(.init.begin) - 0xffffffff80000000) {
		__init_begin = .;
	} :init

	.init.text : AT(ADDR(.init.text) - 0xffffffff80000000) {
		_sinittext = .;
		*(.init.text)
		*(.text.startup)
		_einittext = .;
	}

	.init.setup : AT(ADDR(.init.setup) - 0xffffffff80000000) {
		. = ALIGN(16);
		__setup_start = .;
		KEEP(*(.init.setup))
		__setup_end = .;
	}

	.x86_cpu_dev.init : AT(ADDR(.x86_cpu_dev.init) - 0xffffffff80000000) {
		__x86_cpu_dev_start = .;
		*(.x86_cpu_dev.init)
		__x86_cpu_dev_end = .;
	}

	. = ALIGN(4096);
	__init_end = .;

	/*
	 * Per-CPU data is linked at address zero and relocated at run time.
	 */
	. = ALIGN(4096);
	.data..percpu 0 : AT(ADDR(.data..percpu) - 0xffffffff80000000) {
		__per_cpu_load = .;
		*(.data..percpu..first)
		*(.data..percpu..page_aligned)
		*(.data..percpu)
		. = ALIGN(64);
	} :percpu
	. = __per_cpu_load + SIZEOF(.data..percpu);

	. = ALIGN(4096);
	.bss : AT(ADDR(.bss) - 0xffffffff80000000) {
		__bss_start = .;
		*(.bss..page_aligned)
		*(.bss.main)
		*(COMMON)
		__bss_stop = .;
	}

	_end = .;

	/DISCARD/ : {
		*(.eh_frame)
		*(.discard)
		*(.discard.*)
	}

	. = ASSERT((_end - _text <= 0x20000000), "Kernel image bigger than 0x20000000");
}

ASSERT(SIZEOF(.text) > 0, "kernel text is empty");

