//! Symbols that the Rust embedded runtimes `cortex-m-rt` and `riscv-rt`
//! define in Rust or assembly (with `#[no_mangle]`, `#[export_name]` or
//! `.global`), and that their linker scripts (`link.x`, `device.x`, ...)
//! use. A script cannot see these definitions, so their uses are no
//! undefined symbols.
//!
//! The list comes from the sources of the crates, in the
//! `rust-embedded/cortex-m` and `rust-embedded/riscv` repositories. Symbols
//! that the crates' own scripts define with `PROVIDE` and that a program
//! may override are listed as well.

/// A symbol defined by a Rust embedded runtime.
#[derive(Debug)]
pub struct KnownSymbol {
    pub name: &'static str,
    /// The crate that defines it: `"cortex-m-rt"` or `"riscv-rt"`, or both
    /// separated by `", "` for a name that both define.
    pub source: &'static str,
    /// One or two sentences on what it is.
    pub doc: &'static str,
}

/// The runtime symbol `name`, if it is one.
pub fn lookup_known(name: &str) -> Option<&'static KnownSymbol> {
    KNOWN.iter().find(|s| s.name == name)
}

const CORTEX_M: &str = "cortex-m-rt";
const RISCV: &str = "riscv-rt";
const BOTH: &str = "cortex-m-rt, riscv-rt";

const fn sym(name: &'static str, source: &'static str, doc: &'static str) -> KnownSymbol {
    KnownSymbol { name, source, doc }
}

const CORTEX_M_EXCEPTION: &str = "A Cortex-M exception handler. `link.x` provides it as \
     `DefaultHandler` unless the program defines it with `#[exception]`.";

const RISCV_EXCEPTION: &str = "A RISC-V exception handler. `exceptions.x` provides it as \
     `ExceptionHandler` unless the program defines it with `#[exception]`.";

const RISCV_INTERRUPT: &str = "A RISC-V core interrupt handler. `interrupts.x` provides it \
     as `DefaultHandler` unless the program defines it with `#[core_interrupt]`.";

const RISCV_INTERRUPT_TRAP: &str = "The trap entry of a RISC-V core interrupt. \
     `interrupts.x` provides it as `_start_DefaultHandler_trap` unless `#[core_interrupt]` \
     defines it for the handler.";

static KNOWN: &[KnownSymbol] = &[
    // Both runtimes.
    sym(
        "main",
        BOTH,
        "The entry function of the program, exported by the `#[entry]` attribute and \
         called by the runtime once memory is initialized.",
    ),
    sym(
        "__pre_init",
        BOTH,
        "A function run before RAM is initialized, exported by the `#[pre_init]` \
         attribute. `cortex-m-rt` provides it as `DefaultPreInit`, which does nothing.",
    ),
    sym(
        "DefaultHandler",
        BOTH,
        "The handler of the exceptions (`cortex-m-rt`) or interrupts (`riscv-rt`) \
         that have none of their own, which the program may define. `cortex-m-rt` \
         provides it as `DefaultHandler_`, `riscv-rt` as `abort`.",
    ),
    // cortex-m-rt
    sym(
        "Reset",
        CORTEX_M,
        "The reset handler written in assembly, and the entry point of the program. It \
         initializes RAM and calls `main`.",
    ),
    sym(
        "__RESET_VECTOR",
        CORTEX_M,
        "The reset vector, a pointer to `Reset`, placed in the section \
         `.vector_table.reset_vector`.",
    ),
    sym(
        "__EXCEPTIONS",
        CORTEX_M,
        "The table of the 14 exception vectors after the reset vector, placed in the \
         section `.vector_table.exceptions`.",
    ),
    sym(
        "__INTERRUPTS",
        CORTEX_M,
        "The table of device interrupt vectors, placed in the section \
         `.vector_table.interrupts`, usually by a device crate.",
    ),
    sym(
        "DefaultHandler_",
        CORTEX_M,
        "The default body of `DefaultHandler`, an endless loop.",
    ),
    sym(
        "HardFault_",
        CORTEX_M,
        "The default body of `HardFault`, an endless loop, placed in the section \
         `.HardFault.default`.",
    ),
    sym(
        "DefaultPreInit",
        CORTEX_M,
        "The default `__pre_init`, which does nothing.",
    ),
    sym(
        "HardFaultTrampoline",
        CORTEX_M,
        "The HardFault trampoline that `link.x` keeps with `EXTERN`. The trampoline \
         code itself is in the section `.HardFaultTrampoline`.",
    ),
    sym(
        "HardFault",
        CORTEX_M,
        "The HardFault exception handler, defined with `#[exception]`. `link.x` \
         provides it as `HardFault_`.",
    ),
    sym(
        "_HardFault",
        CORTEX_M,
        "The function that `#[exception]` exports for a `HardFault` handler. With the \
         trampoline, `HardFault` calls it with the exception frame.",
    ),
    sym("NonMaskableInt", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("MemoryManagement", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("BusFault", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("UsageFault", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("SecureFault", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("SVCall", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("DebugMonitor", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("PendSV", CORTEX_M, CORTEX_M_EXCEPTION),
    sym("SysTick", CORTEX_M, CORTEX_M_EXCEPTION),
    // riscv-rt
    sym(
        "_start",
        RISCV,
        "The entry point of the program, written in assembly. It sets up the stack \
         and global pointers, calls `__pre_init`, initializes RAM and jumps to \
         `_start_rust`.",
    ),
    sym(
        "_start_rust",
        RISCV,
        "The Rust start code that `_start` jumps to. It calls `_setup_interrupts` and \
         then `hal_main`.",
    ),
    sym(
        "_start_trap_rust",
        RISCV,
        "The Rust trap handler, which dispatches to the exception and interrupt \
         handlers.",
    ),
    sym(
        "_default_abort",
        RISCV,
        "The default `abort`, an endless loop, placed in the section `.text.abort`.",
    ),
    sym(
        "abort",
        RISCV,
        "Called when the program cannot go on. `link.x` provides it as \
         `_default_abort`.",
    ),
    sym(
        "_default_mp_hook",
        RISCV,
        "The default `_mp_hook`: hart 0 goes on starting the program and the other \
         harts wait.",
    ),
    sym(
        "_mp_hook",
        RISCV,
        "Decides on a multi-hart target which harts start the program. `link.x` \
         provides it as `_default_mp_hook`.",
    ),
    sym(
        "_pre_init_trap",
        RISCV,
        "The trap handler used while the runtime starts. `link.x` provides it as \
         `_default_abort`.",
    ),
    sym(
        "_default_start_trap",
        RISCV,
        "The default trap entry, written in assembly: it saves the registers and calls \
         `_start_trap_rust`.",
    ),
    sym(
        "_start_trap",
        RISCV,
        "The trap entry the trap vector points to. `link.x` provides it as \
         `_default_start_trap`.",
    ),
    sym(
        "_pre_default_start_trap_ret",
        RISCV,
        "Where a custom `_pre_default_start_trap` jumps back to, in the default trap \
         entry.",
    ),
    sym(
        "_start_DefaultHandler_trap",
        RISCV,
        "The trap entry of core interrupts that have no handler of their own.",
    ),
    sym(
        "_continue_interrupt_trap",
        RISCV,
        "The common rest of the trap entries of core interrupts.",
    ),
    sym(
        "_setup_interrupts",
        RISCV,
        "Sets up the trap vector before `main` is called. The default sets it to \
         `_start_trap`; the program can replace it with `#[setup_interrupts]`.",
    ),
    sym(
        "_dispatch_exception",
        RISCV,
        "Calls the handler of an exception; the program can replace it.",
    ),
    sym(
        "_dispatch_core_interrupt",
        RISCV,
        "Calls the handler of a core interrupt; the program can replace it.",
    ),
    sym(
        "_vector_table",
        RISCV,
        "The vector table of core interrupts, used instead of `_start_trap` with the \
         `v-trap` feature.",
    ),
    sym(
        "__post_init",
        RISCV,
        "A function run after RAM is initialized, exported by the `#[post_init]` \
         attribute.",
    ),
    sym(
        "hal_main",
        RISCV,
        "Called by the runtime to start the program. `link.x` provides it as `main`, \
         and a HAL crate can put its own set-up in between.",
    ),
    sym(
        "ExceptionHandler",
        RISCV,
        "The handler of the exceptions that have none of their own, which the program \
         may define. `link.x` provides it as `abort`.",
    ),
    sym("InstructionMisaligned", RISCV, RISCV_EXCEPTION),
    sym("InstructionFault", RISCV, RISCV_EXCEPTION),
    sym("IllegalInstruction", RISCV, RISCV_EXCEPTION),
    sym("Breakpoint", RISCV, RISCV_EXCEPTION),
    sym("LoadMisaligned", RISCV, RISCV_EXCEPTION),
    sym("LoadFault", RISCV, RISCV_EXCEPTION),
    sym("StoreMisaligned", RISCV, RISCV_EXCEPTION),
    sym("StoreFault", RISCV, RISCV_EXCEPTION),
    sym("UserEnvCall", RISCV, RISCV_EXCEPTION),
    sym("SupervisorEnvCall", RISCV, RISCV_EXCEPTION),
    sym("MachineEnvCall", RISCV, RISCV_EXCEPTION),
    sym("InstructionPageFault", RISCV, RISCV_EXCEPTION),
    sym("LoadPageFault", RISCV, RISCV_EXCEPTION),
    sym("StorePageFault", RISCV, RISCV_EXCEPTION),
    sym("SupervisorSoft", RISCV, RISCV_INTERRUPT),
    sym("MachineSoft", RISCV, RISCV_INTERRUPT),
    sym("SupervisorTimer", RISCV, RISCV_INTERRUPT),
    sym("MachineTimer", RISCV, RISCV_INTERRUPT),
    sym("SupervisorExternal", RISCV, RISCV_INTERRUPT),
    sym("MachineExternal", RISCV, RISCV_INTERRUPT),
    sym("_start_SupervisorSoft_trap", RISCV, RISCV_INTERRUPT_TRAP),
    sym("_start_MachineSoft_trap", RISCV, RISCV_INTERRUPT_TRAP),
    sym("_start_SupervisorTimer_trap", RISCV, RISCV_INTERRUPT_TRAP),
    sym("_start_MachineTimer_trap", RISCV, RISCV_INTERRUPT_TRAP),
    sym(
        "_start_SupervisorExternal_trap",
        RISCV,
        RISCV_INTERRUPT_TRAP,
    ),
    sym("_start_MachineExternal_trap", RISCV, RISCV_INTERRUPT_TRAP),
];
