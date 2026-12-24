//! The loader's front door under hostile images.
//!
//! The unit tests in `elf.rs` each refuse one hand-made fault. This one builds
//! two hundred thousand images whose headers are wrong in combinations nobody
//! thought of, and holds the parser to one rule: refuse, or return a plan that
//! is safe to map. What "safe" means is worked out here from the image bytes,
//! page by page, not by asking the parser. The seed is fixed, so a failure
//! repeats.

use kshared::elf::{
    ElfError, LoadPlan, MAX_SEGMENTS, MAX_TOTAL_PAGES, USER_IMAGE_BASE, USER_IMAGE_END, parse_elf64,
};
use std::collections::{HashMap, HashSet};

const PAGE: u64 = 4096;
const HEADERS: usize = 64;
const PHENT: usize = 56;

/// SplitMix64: small, seeded, and no crate to trust.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

fn put(img: &mut [u8], at: usize, bytes: &[u8]) {
    img[at..at + bytes.len()].copy_from_slice(bytes);
}

fn word(img: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(img[at..at + 8].try_into().unwrap())
}

/// Mostly plausible segments, so that the checks behind the first one are
/// reached, then sometimes a random byte or a cut tail on top.
fn hostile_image(rng: &mut Rng) -> Vec<u8> {
    let count = 1 + rng.below(MAX_SEGMENTS as u64 + 2) as usize;
    let data_off = HEADERS + PHENT * count;
    let mut img = vec![0u8; data_off + 512];
    put(&mut img, 0, &[0x7f, b'E', b'L', b'F', 2, 1, 1]);
    put(&mut img, 16, &2u16.to_le_bytes());
    put(&mut img, 18, &62u16.to_le_bytes());
    put(&mut img, 32, &(HEADERS as u64).to_le_bytes());
    put(&mut img, 54, &(PHENT as u16).to_le_bytes());
    put(&mut img, 56, &(count as u16).to_le_bytes());

    let mut cursor = USER_IMAGE_BASE;
    for i in 0..count {
        let ph = HEADERS + PHENT * i;
        let memsz = match rng.below(12) {
            0 => 0,
            1 => PAGE * (1 + rng.below(70)),
            2 if rng.one_in(4) => rng.next(),
            _ => 1 + rng.below(3 * PAGE),
        };
        let filesz = match rng.below(24) {
            0 => rng.below(1024),
            _ => rng.below(memsz.clamp(1, 500)),
        };
        let vaddr = match rng.below(24) {
            0 if rng.one_in(4) => rng.next(),
            1 => USER_IMAGE_END - PAGE * rng.below(3),
            2 => cursor + rng.below(PAGE),
            3 => USER_IMAGE_BASE + PAGE * rng.below(8),
            _ => cursor,
        };
        cursor = vaddr.wrapping_add(memsz).div_ceil(PAGE).wrapping_mul(PAGE);
        if !(USER_IMAGE_BASE..USER_IMAGE_END).contains(&cursor) {
            cursor = USER_IMAGE_BASE;
        }
        let flags: u32 = match rng.below(40) {
            0 => 7,
            1..=20 => 5,
            _ => 6,
        };
        let shift = if rng.one_in(20) { 1024 } else { 8 };
        let file_start = data_off as u64 + rng.below(shift);
        put(&mut img, ph, &u32::from(!rng.one_in(16)).to_le_bytes());
        put(&mut img, ph + 4, &flags.to_le_bytes());
        put(&mut img, ph + 8, &file_start.to_le_bytes());
        put(&mut img, ph + 16, &vaddr.to_le_bytes());
        put(&mut img, ph + 32, &filesz.to_le_bytes());
        put(&mut img, ph + 40, &memsz.to_le_bytes());
    }
    // An entry point aimed at the start or just past the end of some segment.
    let ph = HEADERS + PHENT * rng.below(count as u64) as usize;
    let size = word(&img, if rng.one_in(2) { ph + 32 } else { ph + 40 });
    let into = match rng.below(4) {
        0 => size,
        1 => size.wrapping_sub(1),
        _ => 0,
    };
    let entry = word(&img, ph + 16).wrapping_add(into);
    put(&mut img, 24, &entry.to_le_bytes());

    if rng.one_in(8) {
        let at = rng.below(data_off as u64) as usize;
        img[at] = rng.next() as u8;
    }
    if rng.one_in(16) {
        img.truncate(rng.below(img.len() as u64 + 1) as usize);
    }
    img
}

/// Everything the kernel relies on when it maps `plan` without looking again.
fn assert_safe(img: &[u8], plan: &LoadPlan) {
    let mut pages = HashSet::new();
    let mut entry_ok = false;
    for seg in plan.segments() {
        assert!(!(seg.writable && seg.executable), "W+X page: {seg:?}");
        assert_eq!(seg.vaddr % PAGE, 0, "unaligned: {seg:?}");
        assert!(seg.filesz <= seg.memsz, "file bytes past the end: {seg:?}");
        let end = seg.vaddr.checked_add(seg.memsz).expect("wraps");
        assert!(
            seg.vaddr >= USER_IMAGE_BASE && end <= USER_IMAGE_END,
            "outside the user window: {seg:?}"
        );
        let file = img.get(seg.file_start..seg.file_start + seg.filesz as usize);
        assert!(file.is_some(), "reads past the image: {seg:?}");
        for page in seg.vaddr / PAGE..end.div_ceil(PAGE) {
            assert!(pages.insert(page), "page {page:#x} mapped twice");
        }
        entry_ok |= seg.executable && (seg.vaddr..seg.vaddr + seg.filesz).contains(&plan.entry);
    }
    assert!(pages.len() as u64 <= MAX_TOTAL_PAGES, "page budget broken");
    assert!(entry_ok, "entry {:#x} is not program code", plan.entry);

    // Nothing left out: every loadable header with a size is in the plan.
    let table = word(img, 32) as usize;
    let size = u16::from_le_bytes([img[54], img[55]]) as usize;
    let wanted = (0..u16::from_le_bytes([img[56], img[57]]) as usize)
        .map(|i| table + i * size)
        .filter(|&ph| img[ph..ph + 4] == [1, 0, 0, 0] && word(img, ph + 40) != 0)
        .map(|ph| word(img, ph + 16));
    assert!(
        wanted.eq(plan.segments().iter().map(|s| s.vaddr)),
        "a segment was dropped or moved"
    );
}

#[test]
fn a_hostile_image_is_refused_or_safe_to_map() {
    let mut rng = Rng(0x0511_15ee_d000);
    let mut accepted = 0u32;
    let mut several = 0u32;
    let mut refused: HashMap<String, u32> = HashMap::new();
    for _ in 0..200_000 {
        let img = hostile_image(&mut rng);
        match parse_elf64(&img) {
            Ok(plan) => {
                assert_safe(&img, &plan);
                accepted += 1;
                several += u32::from(plan.segments().len() >= 3);
            }
            Err(e) => *refused.entry(format!("{e:?}")).or_default() += 1,
        }
    }
    println!("accepted {accepted}, {several} of them with 3+ segments; refused {refused:?}");
    // The run proves nothing if one side of it is empty.
    assert!(
        accepted > 5_000 && several > 1_000,
        "too few plans were checked: {accepted}, {several}"
    );
    for kind in [
        ElfError::Truncated,
        ElfError::BadMagic,
        ElfError::BadClass,
        ElfError::NotStaticExecutable,
        ElfError::WritableAndExecutable,
        ElfError::OutsideUserWindow,
        ElfError::Unaligned,
        ElfError::BadSegmentSize,
        ElfError::Overlap,
        ElfError::TooManySegments,
        ElfError::TooManyPages,
        ElfError::EntryNotExecutable,
    ] {
        assert!(
            refused.contains_key(&format!("{kind:?}")),
            "no image was refused as {kind:?}"
        );
    }
}
