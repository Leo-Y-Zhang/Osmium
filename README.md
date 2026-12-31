# Osmium

A small operating system for x86_64 in Rust — **private by construction, light by
measurement**.

[![CI](https://github.com/Leo-Y-Zhang/Osmium/actions/workflows/ci.yml/badge.svg)](https://github.com/Leo-Y-Zhang/Osmium/actions/workflows/ci.yml)

![The Osmium shell answering `help`, then `crash` demonstrating fault isolation — a ring-3 program page-faults and is terminated by the kernel while its neighbour exits unharmed and the shell keeps running](docs/screenshot.png)

Osmium boots from BIOS or UEFI, renders its own glyph console on the framebuffer,
takes keyboard input through an async executor, drops you at a shell, and runs
user programs in ring 3 under **preemptive multitasking with per-task address
spaces and fault isolation** — a crashing program is terminated alone, and the
machine keeps running — inside 24 MiB of RAM. Every push to `main` must boot in
QEMU under CI and pass an in-kernel self-test battery; `main` is never
un-bootable.

## Privacy by construction

Claims the code cannot violate, each with a named enforcement mechanism rather
than a policy:

- **No network stack exists.** Nothing can phone home — the capability is
  absent, not disabled. Enforced by CI's `no-network-no-storage` gate on every
  push: the crates that link into the kernel and the I/O ports it opens must
  each equal a fixed list, and the sources and manifests are searched for
  driver and protocol names, so a new crate or a new port fails the build
  whatever it is called.
- **No persistence.** RAM-only live system: no disk writes, and the filesystem
  (M12) exists only in memory, so a cold boot is a clean slate. The same CI
  gate covers storage drivers, and every CI boot sha256s the disk image before
  and after the run and fails if a byte changed — with the battery now
  *creating, reading and deleting files* during that boot, so the claim is
  checked behaviourally against the filesystem itself rather than just by the
  absence of a driver.
- **Freed memory is zeroed.** Heap blocks are scrubbed before they re-enter the
  free list, and physical frames are scrubbed both as they are handed out and
  the moment they are reclaimed (M11) — verified by boot-time sentinel
  self-tests that were each observed failing when the scrubbing was
  deliberately removed.
- **Keystrokes stay on-screen.** Input renders to the local console only; it
  never reaches the serial port. This one holds by construction — the input
  path contains no serial writes, and the `panic` command's message is fixed in
  the source precisely so typed text has no route there. A CI job boots the
  shipped image, types a sentinel through the QEMU monitor — including *into a
  file*, which it then prints back with `cat` — and fails if the serial port
  emits anything at all after boot.

The kernel also drops user code to ring 3 under the CPU-advertised SMEP, SMAP
and UMIP protections, so a supervisor bug cannot execute or blindly read a user
page. The `privacy` command states all of this at the prompt, with the
protections this CPU actually has switched on.

## Light by measurement

- Boots and passes the full battery with a measured floor of **21 MiB** of RAM
  on BIOS and **46 MiB** on UEFI (the difference is OVMF's own footprint, not
  the kernel's). CI boots at 24 and 48 MiB — floor plus a small, recorded
  headroom for QEMU-version variance — so a real RAM-hunger regression fails
  the build. The boot test also cross-checks the kernel's own memory-map
  report against the configured size, so the figure is measured, not quoted.
- Disk images are **2.1–2.5 MiB**, asserted under a 3 MiB budget on every build.
- The shell is up about **20 ms after interrupts enable** — CI parses that
  figure from the boot log and fails above a 200 ms ceiling (PIT-measured, shown
  in the banner — the timer cannot see the boot stages before it starts, so
  that is the honest span).

## What's inside

The kernel, scheduler, program loader, shell and filesystem are this repository's own. Ready-made
crates supply the boot loader (`bootloader`), the CPU table types (`x86_64`), the heap allocator
(`linked_list_allocator`), the interrupt-controller, keyboard-decoding and serial code (`pic8259`,
`pc-keyboard`, `uart_16550`) and the console font (`noto-sans-mono-bitmap`).

- BIOS + UEFI boot via the [`bootloader`](https://github.com/rust-osdev/bootloader)
  crate — both images built by `cargo xtask`, no external imaging tools
- A framebuffer glyph console (Noto Sans Mono bitmap) that honours the
  negotiated pixel format; CI boots both firmwares, which negotiate different
  layouts, so format assumptions cannot survive
- GDT/TSS with dedicated IST stacks (double fault, NMI, machine check): a kernel
  stack overflow lands in the
  double-fault handler and says so instead of triple-faulting — and a self-test
  proves it on every push
- IDT, remapped PIC, 100 Hz PIT, PS/2 keyboard IRQ feeding a lock-free scancode
  queue (interrupt handlers never allocate and never hold two locks: the PIC's,
  for the end-of-interrupt write, then in the timer alone the scheduler's; no
  other code holds either while interrupts are enabled)
- Physical frame allocator over the boot memory map, offset page table, and a
  1 MiB kernel heap
- A cooperative async executor (waker-based); the keyboard stream and the shell
  are async tasks, and an idle Osmium sits in `hlt`
- **Ring 3, a system-call path, and an ELF loader**: the kernel parses a
  real, linker-scripted Rust ELF (`user/hello`), maps each `PT_LOAD` segment
  with per-segment W^X permissions, drops to CPL 3 to run it, and takes it
  back through an `int 0x80` syscall (`SYS_WRITE`/`SYS_EXIT`). The parser is
  host-tested and refuses W+X segments, out-of-window addresses and malformed
  images; self-tests prove the program executed in ring 3, that a W+X image
  is refused, and that no kernel mapping is ever user-accessible
- **SMEP, SMAP and UMIP**: each CPUID-gated and set in CR4 when the CPU
  advertises it, read back and asserted; the loader copies user segments
  through the kernel's physical alias so SMAP stays on with no `stac` in the
  hot path, and a self-test requires every advertised bit to be live
- **Preemptive multitasking of ring-3 tasks**: the timer tick drives a
  round-robin context switch — full register file saved on a per-task kernel
  stack, TSS RSP0 retargeted per switch — so a user program that never yields
  loses the CPU anyway. The battery proves it by exit order (a short program
  launched *second* exits *first*, while an unyielding 30M-iteration compute
  loop is still running), proves register integrity with an exact checksum
  across every switch, and proves the timer entry scrubs `EFLAGS.AC` against
  a program that holds it hostile for its whole run. The kernel itself stays
  non-preemptible, which is what keeps the locking rules simple; `sched` in
  the shell shows the two programs' output interleaving live
- **Per-task address spaces**: every program runs on its own page-table root,
  loaded into CR3 at each context switch — two programs can occupy the *same*
  virtual addresses simultaneously, each seeing only its own memory. The
  battery runs two instances of one image at one VA and asserts each read its
  own pristine data segment (a shared page would leak the first instance's
  write to the second — and did, when the CR3 switch was deliberately
  deleted). The kernel's own page table never carries a user-accessible entry
  at all, which the page-table audit now asserts in its strongest form
- **A RAM-only filesystem**: a flat namespace of small files in a fixed arena,
  with no allocator and no disk — `write`, `ls`, `cat`, `rm`. Refusal-first
  like the ELF loader (bad names, duplicates, a full table or arena are each a
  named error), and deleting scrubs the file's bytes and compacts the arena, so
  freed space is reusable and deleted content does not linger
- The shell: `help`, `echo`, `clear`, `mem`, `uptime`, `sysinfo`, `privacy`,
  `keymap` (us/uk), `ls`, `write`, `cat`, `rm`, `user`, `sched`, `crash`,
  `selftest`, `panic`, `shutdown` —
  with an insertion cursor, arrow keys, Home/End, Ctrl-U/L/C, and history
  (it keeps neither a `write` line nor one whose command it does not know,
  which may be a mistyped `write`, so the text of a deleted file cannot be
  recalled)
- Panic screens that report the failure on both the console and the serial
  port; never a silent hang

## Testing

Four layers, all run by CI on every push:

- **In-QEMU battery** (`cargo xtask test`): boot, console rendering, `int3`
  handling, IDT-vector presence, PIT ticks, heap allocation and an
  oversized-allocation refusal, the zero-on-free sentinel, the
  fresh-page scrub (the frame is deliberately soiled first, so the test proves
  the kernel's zeroing rather than the emulator's), a page-table audit that no
  mapping is user-accessible — run again after the ring-3 teardown — kernel-heap
  NX, the executor waker path, a scripted shell session via injected scancodes,
  a W+X ELF image refused, the embedded `hello` ELF run at CPL 3, the
  preemption proof (an unyielding compute program is preempted so a
  later-launched one exits first, with an exact cross-checked checksum proving
  the register file survives every context switch, and the timer entry's
  `EFLAGS.AC` scrub proven against a hostile program), the address-space
  isolation proof (two instances of one image at the same virtual addresses,
  each seeing only its own memory), the fault-isolation proof (a page-faulting
  program is terminated alone — repeated until the kill path is seen resuming
  its surviving neighbour — and a fault in the last task alive returns cleanly
  to the launcher), the frame-reclamation proof (in-use frames land exactly
  back on the pre-run baseline, warm runs are served entirely from the free
  list, and both scrubs — at free time and again at hand-out — are proven
  separately, each observed failing on its own), the filesystem round trip
  (empty at boot, one shared instance, a file created, read back and deleted
  with its bytes scrubbed), per-page W^X flag
  plumbing,
  and stack-overflow-to-double-fault — on BIOS *and* UEFI at the pinned
  minimal RAM sizes.
- **Shipped-image boot** (`cargo xtask test --shipped`): the exact image a user
  would boot must reach the shell.
- **The same bytes again**: three builds of the commit, on three machines, must
  give identical images ([why](#where-an-image-came-from)).
- **Host tests** (`cargo test -p kshared`): the line editor, command parser,
  frame-range arithmetic, the ELF parser and the filesystem are pure logic and
  are tested natively — the filesystem lives there precisely so its rules can
  be watched failing on a laptop instead of inferred from a boot log.

Every battery test has been observed failing at least once via deliberate
mutation — delete the heap scrub, delete the frame scrub, break the waker,
remove the IST stack, gut the `int3` handler — because a test never seen
failing is decoration. That discipline caught a real bug here: LLVM optimised
the original sentinel test to nothing (dead-store elimination plus undef-read
folding), so it kept passing with the scrubbing deleted. The checks are now
volatile on both sides.

## Building and running

You need Rust via rustup (the pinned toolchain in `rust-toolchain.toml`
installs itself on first build) and QEMU on PATH — or point `OSMIUM_QEMU` at
the binary.

```
cargo xtask build            # BIOS + UEFI disk images into target/img/
cargo xtask run              # boot the BIOS image in a QEMU window
cargo xtask run --uefi       # boot via UEFI (OVMF firmware fetched automatically)
cargo xtask test             # the CI gate: headless boot + self-test battery
cargo xtask test --shipped   # boot the real image to the shell
```

The kernel uses exactly one unstable feature (`abi_x86_interrupt`, required for
IDT handlers); a CI gate fails the build if any other nightly feature creeps
in. The image-build tooling itself needs the pinned nightly because the
bootloader's build system uses `-Zbuild-std`.

## Real hardware

Osmium is proven on both firmwares under QEMU 11.1; it has **not** yet been
validated on a physical machine, and the honest position is worth stating
rather than implying otherwise. To try it on metal, write a raw image to a USB
stick (`dd if=target/img/osmium-bios.img of=/dev/sdX bs=4M` — pick the right
device) and boot it in legacy/CSM mode. Known caveats before anyone does:

- **Input is PS/2** (port `0x60`, IRQ 1). A USB keyboard needs the firmware's
  legacy PS/2 emulation; a machine in pure-UEFI mode with that disabled will
  likely have a dead keyboard, though the boot and self-tests are unaffected.
- **`shutdown` halts rather than powering off** on hardware without the QEMU
  debug-exit port — it says so and stops, as the App Flow documents.
- Scroll performance is untested on real, uncached framebuffers.

If you boot Osmium on a real machine, record the make, firmware and what
happened — that observation is worth more than any amount of emulator CI. File
it with the [real-hardware boot report form](https://github.com/Leo-Y-Zhang/Osmium/issues/new?template=hardware-report.yml),
and results collect in [docs/HARDWARE.md](docs/HARDWARE.md).

## Roadmap

Ring 3 + syscalls landed as M6; ELF loading landed as M7 (the user programs
are real linker-scripted Rust binaries); preemptive multitasking of ring-3
tasks landed as M8; per-task address spaces landed as M9 (tasks are isolated
from each other as well as from the kernel); fault isolation landed as M10 —
a ring-3 fault terminates the offending task and nothing else, while a
kernel-context fault still panics, because a kernel bug is not a schedulable
event (try it: the `crash` shell command page-faults a program next to a
healthy one); frame reclamation landed as M11 — a run's frames all come back,
scrubbed, so repeated runs no longer creep towards RAM exhaustion (try it:
`user`, then `mem`, twice — in-use holds still while reclaimed grows); a
RAM-only filesystem landed as M12 (`write`, `ls`, `cat`, `rm` — flat,
refusal-first, and deleting scrubs the bytes and compacts the arena). Still
ahead: APIC/HPET and SMP. Networking is on no roadmap; if it ever lands, it
ships off by default.

## Try it without building

Tagged releases carry prebuilt BIOS and UEFI images that were **boot-proven in
CI as the exact uploaded bytes**. Download `osmium-bios.img` from the
[releases page](https://github.com/Leo-Y-Zhang/Osmium/releases) and:

```
qemu-system-x86_64 -drive format=raw,file=osmium-bios.img -m 24M
```

## Where an image came from

`SHA256SUMS` lies beside the images, so it finds a damaged download and nothing
more: whoever can replace an image can replace its checksum too. Two checks do
not rest on the release page.

**Ask what built it.** The release workflow signs a
[build attestation](https://docs.github.com/en/actions/concepts/security/artifact-attestations)
for both images. **This starts with the first release after v0.6.0; v0.1.0 to
v0.6.0 have none**, and the command answers `HTTP 404` for them. With the GitHub
CLI, signed in:

```
gh attestation verify osmium-bios.img --repo Leo-Y-Zhang/Osmium \
  --signer-workflow Leo-Y-Zhang/Osmium/.github/workflows/release.yml \
  --source-digest COMMIT
```

`COMMIT` is the full hash of the commit you expect, for example from
`git rev-parse 'TAG^{commit}'` in your own clone. It must not be empty: then the
commit is not checked. Success proves that GitHub ran
that workflow on that commit and that these exact bytes came out; one changed
byte is refused. This is SLSA Build Level 2. It does not prove that the commit is
harmless: someone who can push a tag gets a true attestation for their own code,
which is why the command names the commit.

**Build it again.** One commit gives the same bytes every time, so the image can
be checked without trusting GitHub's signature or this repository's workflow. On
x86-64 Linux with Docker, in a fresh clone at the tag:

```
docker run --rm -v "$PWD":/osmium -w /osmium \
  -e CARGO_HOME=/home/runner/.cargo -e RUSTUP_HOME=/home/runner/.rustup \
  rust:slim cargo xtask build
sha256sum target/img/*.img
```

The two paths are part of the recipe: the compiler writes the location of library
sources into panic messages, so other paths give other bytes. On every push CI
runs this command and compares the result with two ordinary builds, byte for byte.

It works backwards too. Rebuilt on 31 December 2026, the BIOS images of all six
releases from v0.1.0 to v0.6.0 came out exactly as published. Their UEFI images
differ from the published ones in at most 96 bytes of 2 MiB, all of them labels:
the time of the build, the id of a debug file, two random disk identifiers and
the checksums over those. These labels are fixed now, so from the next release on
the UEFI image can be compared in the same way.

## Documents

- [PRINCIPLES.md](PRINCIPLES.md) — one page: what it promises, the rules of the code
  and the threat model, with what is still open.
- [ARCHITECTURE.md](docs/ARCHITECTURE.md) — a code-anchored walk from firmware
  to the shell prompt, with the keystroke dataflow diagram and the ring-3
  round trip.
- [PRD.md](docs/PRD.md) — scope, success criteria, and the deliberate non-goals.
- [TDD.md](docs/TDD.md) — the memory map, global-state table, and the inventory
  of every `unsafe` block with the invariant that makes it sound.
- [APP_FLOW.md](docs/APP_FLOW.md) — the command surface and every screen state.
- [DESIGN_BRIEF.md](docs/DESIGN_BRIEF.md) — the visual intent and colour roles.

Third-party licenses (including the embedded Noto font's OFL notice) are in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

## License

Proprietary source-available — see [LICENSE](LICENSE). You may read it, run it, and publish what you find, including a refutation. No reuse, modification, redistribution, or use as machine-learning training data.
