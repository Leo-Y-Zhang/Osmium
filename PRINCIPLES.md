# Principles
Checked: 2026-12-31

One page for the next person who changes this code, and for anyone asked to explain it.

## Product principles
- It starts from one image to a shell, and leaves nothing behind when the power goes: no disk driver, no network driver.
- What you type stays on the screen of that machine. After start-up the serial port is silent.
- A program that crashes ends alone. The shell and the other program go on.
- It stays small: images under 3 MiB, and it starts in 24 MiB of memory on BIOS and 48 MiB on UEFI.
- It is proven in QEMU only. No start on a real machine has been reported, and the README says so. It is for study, not
  for keeping secrets on.

## Design principles
- Refuse first. A program image or a file name is taken only when every check passes, `kshared/src/elf.rs`,
  `kshared/src/ramfs.rs`.
- Logic that needs no hardware lives in a library that runs on any computer, so its rules can be tested without a boot,
  `kshared/src/lib.rs`.
- Memory is wiped when it is given back, on the heap and in whole pages, `kernel/src/memory/heap.rs`,
  `kernel/src/memory/frames.rs`.
- No page of a program may be both written and executed, not even while it is being loaded, `kernel/src/usermode.rs`.
- Interrupt handlers do not allocate, and the kernel is never interrupted by another task, `kernel/src/interrupts.rs`,
  `kernel/src/sched.rs`.
- What may be linked in and which ports may be opened are two fixed lists. One more of either fails the build,
  `.github/workflows/ci.yml`.
- One commit gives one image, byte for byte, on any day and any x86-64 Linux machine, as long as Cargo and rustup lie in
  the folders that the README names, `.cargo/config.toml`, `xtask/src/main.rs`.
- In a release, the jobs that compile may only read, and the jobs that sign and publish compile nothing,
  `.github/workflows/release.yml`.

## Threat model
Worth protecting: what was typed, the kernel from the programs it runs, and the image that people download. The attacker
is a user program that does its worst, and a change that adds a leak without looking like one. Left out on purpose:
someone with a hand on the machine, attacks on the processor itself (Spectre, Meltdown), and secrecy between two people
at one keyboard, because there are no accounts.

| What could go wrong | What stops it | Proof |
| :-- | :-- | :-- |
| A damaged or hostile program image gets a page mapped twice, outside its window, or writable and executable | The parser refuses it; 200,000 broken images are checked page by page by a second method | `kshared/tests/elf_hostile_images.rs::a_hostile_image_is_refused_or_safe_to_map` |
| A program reads or changes the kernel or its neighbour | One page table per program, and an audit that the kernel's table has no user page | `kernel/src/selftest.rs::address_spaces_isolate_same_va`, `kernel/src/selftest.rs::no_stray_user_mappings_after_ring3` |
| A crashing program stops the machine | A fault in user mode ends only that task | `kernel/src/selftest.rs::faulting_task_is_contained` |
| Typed text reaches the serial port | A test types a marker, also into a file, and fails if the port says anything at all | `xtask/src/main.rs::fn privacy` |
| Old contents turn up in new memory | Pages are wiped when freed and again when handed out, each seen to fail alone | `kernel/src/selftest.rs::freed_frame_is_scrubbed`, `kernel/src/selftest.rs::reused_frame_is_scrubbed_on_handout` |
| A driver for a disk or a network arrives under a harmless name | The crates and the ports must equal the two lists | `.github/workflows/ci.yml::the set of I/O ports the kernel opens` |
| `rm` says the bytes were scrubbed, but the up arrow brings back the `write` line that held them | A `write` line is never kept in the history, nor one whose command the shell does not know, because that may be a mistyped `write`. The line editor wipes what it held. What is on the screen stays there until it scrolls away or `clear` is typed | `kshared/src/lib.rs::a_line_that_holds_file_text_is_never_recalled`, `kernel/src/selftest.rs::shell_processes_a_scripted_session` |
| Someone who can change a release changes the image and its checksum together | The release workflow signs a statement that ties each image to its commit, and does not publish an image that fails to verify. Anyone can also build the commit again and compare. The checksum beside the image only finds damage | OPEN: make the next release, the first with a signed statement; v0.1.0 to v0.6.0 have none. Seen on 2026-12-31: a trial image was signed, verified, and refused with one byte changed; v0.1.0 to v0.6.0 were built again, the BIOS images byte for byte, the UEFI images all but at most 96 bytes of labels. That every build gives the same bytes is checked on each push, `.github/workflows/ci.yml::same-bytes` |
