//! Read story saves exported from a PS5 or an Xbox Series console.
//!
//! All platforms encrypt the same story data with the same key. An Xbox save
//! is already the file the runtime keeps. A PS5 save differs in the header
//! version, the header checksum and the integrity trailer, so those are
//! rebuilt and the encrypted data is copied unchanged. Every save has to pass
//! its own integrity checks before and after. The result is an ordinary data
//! folder that goes through the same preview, backup and import as any other.
//!
//! The conversion is adapted from GTA 6 Save to Anything by Noamb15
//! (https://github.com/Noamb15/gta6-save-to-anything, MIT, see
//! third-party/save-to-anything/LICENSE). The format values come from
//! alfizari's GTA-6-Save-decrypt research.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read, Seek},
    path::Path,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use aes::Aes256;
use anyhow::{Context, Result, bail, ensure};
use ctr::cipher::{KeyIvInit, StreamCipher};
use serde::Serialize;

use super::{TITLE, linked, save_layout};

const PROFILE: &str = "0009000000000001";
const SERVICE: &str = "00000000-0000-0000-0000-00007952987a";
const BLOBS: [&str; 2] = ["Save Game Data", "Save Game Header"];

const HEADER: usize = 0x170;
const TAG: usize = 32;
const CHECKSUM: usize = 0x160;
/// Encrypted, with an integrity trailer. Every retail story save has both.
const FLAGS: u32 = 0x180;
const PS5: u32 = 1;
const XBOX: u32 = 2;

// A story save is a few hundred KB, and a PS5 autosave file is 2 MB.
const MAX_SAVE: u64 = 64 << 20;
const MAX_ARCHIVE: u64 = 1 << 30;
pub(super) const MAX_TOTAL: u64 = 1 << 30;
const MAX_ENTRIES: usize = 50_000;

const JSON_START: &[u8] = b"{\"CodeSaveBlocks\":[";

struct Params {
    key: [u8; 32],
    counter: [u8; 16],
    inner: [u32; 8],
    outer: [u32; 8],
}

const KEYS: Params = Params {
    key: [
        0x76, 0xa1, 0x50, 0x74, 0xd1, 0xda, 0xee, 0xa8, 0x7a, 0x1d, 0x19, 0xef, 0xac, 0x61, 0xe8, 0xba,
        0xb3, 0xcc, 0xe5, 0xa1, 0x96, 0x58, 0xc5, 0xf5, 0xcb, 0x99, 0x8d, 0x22, 0x61, 0x91, 0x9e, 0xb2,
    ],
    counter: [
        0x63, 0x70, 0xed, 0xc3, 0xc5, 0x8a, 0xa5, 0x6e, 0xaa, 0xc4, 0x55, 0x0b, 0x68, 0x55, 0x6e, 0x06,
    ],
    inner: [
        0x4710eaaa, 0x037ccc2c, 0x6f0951e4, 0xf47e5cab,
        0x4336b48a, 0xd406ccbd, 0xffb06142, 0x3ab12b69,
    ],
    outer: [
        0x249f1d72, 0x38af7fb4, 0xfb751a8b, 0x18cc9974,
        0x1983ca88, 0x9600194a, 0x1f423665, 0x81b17751,
    ],
};

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Jenkins one-at-a-time over signed bytes.
fn joaat(data: &[u8], seed: u32) -> u32 {
    let mut x = seed;
    for &c in data {
        x = x.wrapping_add(c as i8 as i32 as u32);
        x = x.wrapping_add(x << 10);
        x ^= x >> 6;
    }
    x = x.wrapping_add(x << 3);
    x ^= x >> 11;
    x.wrapping_add(x << 15)
}

fn header_checksum(raw: &[u8]) -> u32 {
    let mut header = raw[..HEADER].to_vec();
    header[CHECKSUM..CHECKSUM + 4].fill(0);
    joaat(&header, 0x4BF6_72ED)
}

struct Header {
    version: u32,
    flags: u32,
    clear: usize,
    decoded: usize,
    timestamp: u64,
    slot: String,
    stored: usize,
}

fn header(raw: &[u8]) -> Option<Header> {
    if raw.len() < HEADER || !raw.starts_with(b"ASAV") || u32_at(raw, 0x14) as usize != HEADER {
        return None;
    }
    let slot = raw[0x128..CHECKSUM].split(|&b| b == 0).next()?;
    Some(Header {
        version: u32_at(raw, 0x04),
        flags: u32_at(raw, 0x10),
        clear: u32_at(raw, 0x18) as usize,
        decoded: u32_at(raw, 0x1C) as usize,
        timestamp: u64::from_le_bytes(raw[0x20..0x28].try_into().unwrap()),
        slot: std::str::from_utf8(slot).ok()?.to_owned(),
        stored: u32_at(raw, 0x168) as usize,
    })
}

fn story_slot(name: &str) -> bool {
    name.strip_prefix("SARC")
        .is_some_and(|n| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// SHA-256 continued from a state that already absorbed one 64-byte block.
fn sha256_resume(state: &[u32; 8], message: &[u8]) -> [u8; 32] {
    let mut state = *state;
    let mut padded = message.to_vec();
    padded.push(0x80);
    padded.resize(padded.len().next_multiple_of(64), 0);
    if padded.len() - message.len() < 9 {
        padded.resize(padded.len() + 64, 0);
    }
    let end = padded.len() - 8;
    let bits = (64 + message.len() as u64) * 8;
    padded[end..].copy_from_slice(&bits.to_be_bytes());
    for block in padded.chunks_exact(64) {
        sha2::compress256(&mut state, &[*sha2::digest::generic_array::GenericArray::from_slice(block)]);
    }
    let mut out = [0; 32];
    for (bytes, word) in out.chunks_exact_mut(4).zip(state) {
        bytes.copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn trailer(covered: &[u8]) -> [u8; 32] {
    sha256_resume(&KEYS.outer, &sha256_resume(&KEYS.inner, covered))
}

/// Decode a raw LZ4 block that has to yield exactly `size` bytes.
fn lz4(input: &[u8], size: usize) -> Option<Vec<u8>> {
    fn length(input: &[u8], at: &mut usize, nibble: u8) -> Option<usize> {
        let mut n = usize::from(nibble);
        if nibble == 15 {
            loop {
                let b = *input.get(*at)?;
                *at += 1;
                n += usize::from(b);
                if b != 255 {
                    break;
                }
            }
        }
        Some(n)
    }
    let mut out = Vec::with_capacity(size);
    let mut at = 0;
    while at < input.len() {
        let token = input[at];
        at += 1;
        let literals = length(input, &mut at, token >> 4)?;
        out.extend_from_slice(input.get(at..at.checked_add(literals)?)?);
        at += literals;
        if at == input.len() {
            break;
        }
        let offset = usize::from(u16::from_le_bytes(input.get(at..at + 2)?.try_into().ok()?));
        at += 2;
        let matched = length(input, &mut at, token & 15)? + 4;
        if offset == 0 || offset > out.len() || out.len() + matched > size {
            return None;
        }
        let start = out.len() - offset;
        for i in start..start + matched {
            out.push(out[i]);
        }
    }
    (out.len() == size).then_some(out)
}

/// The story data of an undamaged save.
fn decrypt(raw: &[u8]) -> Option<Vec<u8>> {
    let h = header(raw)?;
    let decoded = h.decoded.checked_sub(HEADER)?;
    if h.flags != FLAGS
        || u32_at(raw, CHECKSUM) != header_checksum(raw)
        || h.stored > raw.len()
        || h.stored <= HEADER + TAG
        || decoded as u64 > MAX_SAVE
    {
        return None;
    }
    let (covered, tag) = raw[..h.stored].split_at(h.stored - TAG);
    if trailer(covered) != tag {
        return None;
    }
    let mut plain = covered[HEADER..].to_vec();
    ctr::Ctr128BE::<Aes256>::new(&KEYS.key.into(), &KEYS.counter.into())
        .apply_keystream(&mut plain);
    let pad = usize::from(*plain.last()?);
    if plain.len() % 16 != 0 || !(1..=16).contains(&pad) || HEADER + plain.len() - pad != h.clear {
        return None;
    }
    let story = lz4(&plain[..plain.len() - pad], decoded)?;
    story.starts_with(b"JSAV").then_some(story)
}

/// The same save as the Xbox build of the title writes it.
fn for_runtime(raw: &[u8]) -> Option<Vec<u8>> {
    let h = header(raw)?;
    let story = decrypt(raw)?;
    match h.version {
        XBOX => Some(raw.to_vec()),
        PS5 => {
            let mut out = raw[..h.stored - TAG].to_vec();
            put_u32(&mut out, 0x04, XBOX);
            let checksum = header_checksum(&out);
            put_u32(&mut out, CHECKSUM, checksum);
            let tag = trailer(&out);
            out.extend_from_slice(&tag);
            (decrypt(&out)? == story).then_some(out)
        }
        _ => None,
    }
}

/// "Save Game Header", the second blob the title keeps beside each save.
fn save_header(save: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 0x128];
    put_u32(&mut out, 0x00, 6);
    put_u32(&mut out, 0x04, save.len() as u32);
    put_u32(&mut out, 0x08, joaat(save, 0));
    out[0x10..0x18].copy_from_slice(&save[0x20..0x28]); // time
    out[0x18..0x1C].copy_from_slice(&save[0x154..0x158]); // slot
    out[0x1C..0x24].copy_from_slice(&save[0x18..0x20]); // sizes
    out[0x24..0x124].copy_from_slice(&save[0x28..0x128]); // display title
    let mut hash = 0;
    for part in [0x10..0x18, 0x24..0x124, 0x18..0x1C, 0x1C..0x20, 0x20..0x24, 0x08..0x0C] {
        hash = joaat(&out[part], hash);
    }
    put_u32(&mut out, 0x0C, hash);
    out
}

/// Some PS5 tools keep the original save inside chives.dat ("SLAYER1") next
/// to a readable copy. Returns the readable copy's name and the save.
fn wrapped(data: &[u8]) -> Option<(String, &[u8])> {
    let mut rest = data.strip_prefix(b"SLAYER1\0")?.get(4..)?;
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let (name, tail) = tail.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        let (len, tail) = tail.split_first_chunk::<8>()?;
        let len = usize::try_from(u64::from_le_bytes(*len)).ok()?;
        let (body, tail) = tail.split_at_checked(len)?;
        if body.starts_with(b"ASAV") {
            return Some((String::from_utf8_lossy(name).into_owned(), body));
        }
        rest = tail;
    }
    None
}

fn trim_zeros(mut data: &[u8]) -> &[u8] {
    while let [rest @ .., 0] = data {
        data = rest;
    }
    data
}

/// The readable copy no longer matches the save it came with. Importing the
/// original would silently drop the player's edits.
fn edited(original: &[u8], copy: &[u8]) -> bool {
    let Some(story) = decrypt(original) else {
        return false; // Damaged saves are reported as such.
    };
    if copy.starts_with(b"JSAV") {
        return trim_zeros(copy) != trim_zeros(&story);
    }
    let parse = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(trim_zeros(b)).ok();
    let start = story.windows(JSON_START.len()).position(|w| w == JSON_START);
    copy.starts_with(JSON_START)
        && start.is_none_or(|start| {
            let (ours, theirs) = (parse(&story[start..]), parse(copy));
            ours.is_none() || ours != theirs
        })
}

fn interesting(magic: &[u8]) -> bool {
    [&b"ASAV"[..], b"SLAYER1\0", b"JSAV", b"{\"CodeSa"]
        .iter()
        .any(|m| magic.starts_with(m))
}

#[derive(Default)]
struct Files {
    /// Save files by path with forward slashes.
    found: Vec<(String, Vec<u8>)>,
    entries: usize,
    total: u64,
    /// A PS5 export that was not decrypted holds single "sdimg_" files.
    encrypted: bool,
}

impl Files {
    fn add(&mut self, name: String, size: u64, mut data: impl Read, depth: u8) -> Result<()> {
        self.entries += 1;
        ensure!(self.entries <= MAX_ENTRIES, "Choose a folder that holds only your console saves.");
        let file = name.rsplit('/').next().unwrap_or(&name);
        self.encrypted |= file.starts_with("sdimg_");
        let zip = file.to_ascii_lowercase().ends_with(".zip");
        if size > if zip { MAX_ARCHIVE } else { MAX_SAVE } {
            return Ok(());
        }
        let mut bytes = Vec::new();
        data.by_ref().take(8).read_to_end(&mut bytes)?;
        if !(zip || interesting(&bytes)) {
            return Ok(());
        }
        data.take(size.saturating_sub(bytes.len() as u64)).read_to_end(&mut bytes)?;
        self.total += bytes.len() as u64;
        ensure!(self.total <= MAX_TOTAL, "Choose a folder that holds only your console saves.");
        if zip {
            // Saves from a phone or a chat often arrive as a zip inside a zip.
            if depth < 3 {
                self.archive(&name, Cursor::new(bytes), depth + 1)?;
            }
        } else {
            self.found.push((name, bytes));
        }
        Ok(())
    }

    fn archive(&mut self, name: &str, data: impl Read + Seek, depth: u8) -> Result<()> {
        let mut zip = zip::ZipArchive::new(data).with_context(|| format!("Reading {name}"))?;
        for i in 0..zip.len() {
            let entry = zip.by_index(i).with_context(|| format!("Reading {name}"))?;
            if entry.is_file() {
                let path = format!("{name}/{}", entry.name().replace('\\', "/"));
                let size = entry.size();
                self.add(path, size, entry, depth)?;
            }
        }
        Ok(())
    }

    fn folder(&mut self, root: &Path) -> Result<()> {
        let mut pending = vec![root.to_owned()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).with_context(|| format!("Reading {}", dir.display()))? {
                let entry = entry?;
                let meta = entry.metadata()?;
                if linked(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    pending.push(entry.path());
                } else if meta.is_file() {
                    self.file(&entry.path(), meta.len())?;
                }
            }
        }
        Ok(())
    }

    fn file(&mut self, path: &Path, size: u64) -> Result<()> {
        let context = || format!("Opening {}", path.display());
        let file = fs::File::open(path).with_context(context)?;
        self.add(path.to_string_lossy().replace('\\', "/"), size, file, 0)
            .with_context(context)
    }
}

struct Candidate {
    /// PS5 backup copies are used only when the main copy is damaged.
    main: bool,
    timestamp: u64,
    version: u32,
    data: Vec<u8>,
}

fn candidates(files: Vec<(String, Vec<u8>)>) -> Result<BTreeMap<String, Vec<Candidate>>> {
    let mut slots: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
    for (path, data) in &files {
        let save = if let Some((name, save)) = wrapped(data) {
            let beside = match path.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/{name}"),
                None => name,
            };
            if files.iter().any(|(p, copy)| *p == beside && edited(save, copy)) {
                bail!("This save was changed after it was exported. Export it from the console again.");
            }
            save
        } else {
            data
        };
        let Some(h) = header(save).filter(|h| story_slot(&h.slot)) else {
            continue; // Profile and settings stay with this PC.
        };
        slots.entry(h.slot).or_default().push(Candidate {
            main: !path.contains("sce_bu"),
            timestamp: h.timestamp,
            version: h.version,
            data: save.to_vec(),
        });
    }
    for copies in slots.values_mut() {
        copies.sort_by_key(|c| std::cmp::Reverse((c.main, c.timestamp)));
    }
    Ok(slots)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleSaves {
    label: String,
    data_dir: std::path::PathBuf,
    slots: usize,
    newest: Option<u64>,
    /// Story slots without a single undamaged copy.
    skipped: Vec<String>,
    /// The Gamertag whose cloud saves these are.
    account: Option<String>,
}

/// Convert the story saves in a file or folder.
fn unpack(source: &Path, into: &Path) -> Result<ConsoleSaves> {
    let meta = fs::metadata(source).with_context(|| format!("Opening {}", source.display()))?;
    let mut files = Files::default();
    if meta.is_dir() {
        files.folder(source)?;
    } else {
        files.file(source, meta.len())?;
    }
    let encrypted = files.encrypted;
    let slots = candidates(files.found)?;
    if slots.is_empty() {
        ensure!(!encrypted, "This PS5 save is still encrypted. Export it decrypted and try again.");
        bail!("No PS5 or Xbox story saves in {}", source.display());
    }
    write(slots, into)
}

/// Write the console's story saves to `into` as an ordinary data folder.
fn write(slots: BTreeMap<String, Vec<Candidate>>, into: &Path) -> Result<ConsoleSaves> {
    let game = into.join(TITLE).join("saves").join(PROFILE).join(SERVICE);
    let (mut newest, mut platforms, mut skipped) = (None, BTreeSet::new(), Vec::new());
    let mut written = 0;
    for (name, copies) in slots {
        let Some((copy, save)) = copies.iter().find_map(|c| Some((c, for_runtime(&c.data)?))) else {
            skipped.push(name);
            continue;
        };
        let dir = save_layout::container_dir(&game, &name).join("v1");
        fs::create_dir_all(&dir)?;
        // Dates in the import preview compare file times. Use the save's own.
        let time = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(copy.timestamp));
        for (file, bytes) in [
            ("0", save.clone()),
            ("1", save_header(&save)),
            (save_layout::BLOB_COUNT, (BLOBS.len() as u32).to_le_bytes().to_vec()),
            (save_layout::MANIFEST, save_layout::manifest(&name, &name, &BLOBS)),
        ] {
            let path = dir.join(file);
            fs::write(&path, bytes)?;
            if let Some(time) = time {
                fs::File::options().write(true).open(&path)?.set_modified(time)?;
            }
        }
        newest = newest.max(Some(copy.timestamp));
        platforms.insert(if copy.version == PS5 { "PS5" } else { "Xbox" });
        written += 1;
    }
    ensure!(
        written > 0,
        "These saves are damaged or from an unsupported game version: {}",
        skipped.join(", ")
    );
    Ok(ConsoleSaves {
        label: platforms.into_iter().collect::<Vec<_>>().join(" + "),
        data_dir: into.to_owned(),
        slots: written,
        newest,
        skipped,
        account: None,
    })
}

// The converted copy lives from the choice until the import ends.
static PREPARED: Mutex<Option<tempfile::TempDir>> = Mutex::new(None);

pub(super) fn prepare(source: &Path) -> Result<ConsoleSaves> {
    let dir = tempfile::Builder::new().prefix("fantaa-console-saves-").tempdir()?;
    let saves = unpack(source, dir.path())?;
    *PREPARED.lock().unwrap() = Some(dir);
    Ok(saves)
}

pub(super) fn download() -> Result<ConsoleSaves> {
    let (gamertag, files) = super::xbox::fetch()?;
    let slots = candidates(files)?;
    ensure!(!slots.is_empty(), super::xbox::NO_SAVES);
    let dir = tempfile::Builder::new().prefix("fantaa-console-saves-").tempdir()?;
    let saves = ConsoleSaves { account: Some(gamertag), ..write(slots, dir.path())? };
    *PREPARED.lock().unwrap() = Some(dir);
    Ok(saves)
}

pub(super) fn discard() {
    PREPARED.lock().unwrap().take();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn encrypt(version: u32, slot: &str, time: u64, story: &[u8]) -> Vec<u8> {
        // One LZ4 sequence with literals only.
        let mut body = vec![0xF0];
        let mut left = story.len() - 15;
        while left >= 255 {
            body.push(255);
            left -= 255;
        }
        body.push(left as u8);
        body.extend_from_slice(story);
        let clear = HEADER + body.len();
        let pad = 16 - body.len() % 16;
        body.resize(body.len() + pad, pad as u8);
        ctr::Ctr128BE::<Aes256>::new(&KEYS.key.into(), &KEYS.counter.into())
            .apply_keystream(&mut body);
        let mut raw = vec![0; HEADER];
        raw[..4].copy_from_slice(b"ASAV");
        for (at, v) in [
            (0x04, version as usize),
            (0x10, FLAGS as usize),
            (0x14, HEADER),
            (0x18, clear),
            (0x1C, HEADER + story.len()),
            (0x168, HEADER + body.len() + TAG),
        ] {
            put_u32(&mut raw, at, v as u32);
        }
        raw[0x20..0x28].copy_from_slice(&time.to_le_bytes());
        raw[0x128..0x128 + slot.len()].copy_from_slice(slot.as_bytes());
        let checksum = header_checksum(&raw);
        put_u32(&mut raw, CHECKSUM, checksum);
        raw.extend_from_slice(&body);
        let tag = trailer(&raw);
        raw.extend_from_slice(&tag);
        raw
    }

    fn story(text: &str) -> Vec<u8> {
        format!("JSAV............{{\"CodeSaveBlocks\":[\"{text}\"]}}").into_bytes()
    }

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            out.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(bytes).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    fn slayer(name: &str, save: &[u8]) -> Vec<u8> {
        let mut out = b"SLAYER1\0\x01\0\0\0".to_vec();
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&(save.len() as u64).to_le_bytes());
        out.extend_from_slice(save);
        out
    }

    struct Fixture(tempfile::TempDir);
    impl Fixture {
        fn new(name: &str, bytes: &[u8]) -> (Self, std::path::PathBuf) {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join(name);
            fs::write(&path, bytes).unwrap();
            (Self(temp), path)
        }
        fn unpack(&self, source: &Path) -> Result<ConsoleSaves> {
            let into = self.0.path().join("out");
            let _ = fs::remove_dir_all(&into);
            unpack(source, &into)
        }
        fn save(&self, slot: &str) -> Vec<u8> {
            let game = self.0.path().join("out").join(TITLE).join("saves").join(PROFILE).join(SERVICE);
            fs::read(save_layout::container_dir(&game, slot).join("v1/0")).unwrap()
        }
    }

    #[test]
    fn a_ps5_export_becomes_an_ordinary_import_that_keeps_other_slots() {
        let manual = encrypt(PS5, "SARC0000", 2_000, &story("manual"));
        // The autosave sits at the start of a larger, zero padded file.
        let mut auto = encrypt(PS5, "SARC0015", 3_000, &story("auto"));
        auto.resize(64 << 10, 0);
        let bytes = zip(&[
            ("PPSA00000/sdimg_SAVEDATASARC0000/SARC0000", &manual),
            ("PPSA00000/sdimg_SAVEDATASARC0000/sce_sys/icon0.png", b"picture"),
            ("PPSA00000/sdimg_sce_sdmemory/memory.dat", &auto),
            ("PPSA00000/sdimg_SAVEDATAPlayer/Player", &encrypt(PS5, "Player", 9_000, &story("profile"))),
        ]);
        let (fixture, source) = Fixture::new("saves.zip", &bytes);
        let saves = fixture.unpack(&source).unwrap();
        assert_eq!((saves.label.as_str(), saves.slots, saves.newest), ("PS5", 2, Some(3_000)));
        assert!(saves.skipped.is_empty());
        for (slot, text) in [("SARC0000", "manual"), ("SARC0015", "auto")] {
            let save = fixture.save(slot);
            assert_eq!(header(&save).unwrap().version, XBOX);
            assert_eq!(decrypt(&save).unwrap(), story(text));
        }

        let data = fixture.0.path().join("data");
        let game = data.join(TITLE).join("saves").join(PROFILE).join(SERVICE);
        for slot in ["SARC0000", "SARC0004"] {
            let dir = save_layout::container_dir(&game, slot).join("v7");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("0"), b"mine").unwrap();
            fs::write(dir.join("manifest"), save_layout::manifest(slot, slot, &BLOBS[..1])).unwrap();
        }
        let plan = super::super::preview(&saves.data_dir, &data).unwrap();
        assert_eq!((plan.slots, plan.newest, plan.replaced_slots.len()), (2, Some(3_000), 1));
        let done = super::super::import(&saves.data_dir, &data, Some(&plan), Some("PS5")).unwrap();
        assert!(done.backup_id.is_some());
        let read = |slot, file: &str| fs::read(save_layout::container_dir(&game, slot).join(file));
        assert_eq!(decrypt(&read("SARC0000", "v1/0").unwrap()).unwrap(), story("manual"));
        assert_eq!(read("SARC0004", "v7/0").unwrap(), b"mine");
        assert!(read("SARC0000", "v7/0").is_err());
    }

    #[test]
    fn xbox_backups_nested_zips_folders_and_single_files_are_read_unchanged() {
        let save = encrypt(XBOX, "SARC0002", 5_000, &story("xbox"));
        let inner = zip(&[
            ("xbox-cloud/SARC0002/Save Game Data", &save),
            ("saves/1/2/SARC0002~f3a9b2e1a0576930/v1/0", &save),
        ]);
        let outer = zip(&[("download/backup.zip", &inner)]);
        for (name, bytes) in [("a.zip", &inner), ("b.zip", &outer), ("SARC0002", &save)] {
            let (fixture, source) = Fixture::new(name, bytes);
            let saves = fixture.unpack(&source).unwrap();
            assert_eq!((saves.label.as_str(), saves.slots), ("Xbox", 1), "{name}");
            assert_eq!(fixture.save("SARC0002"), save);
        }
        let (fixture, source) = Fixture::new("a.zip", &inner);
        assert_eq!(fixture.unpack(source.parent().unwrap()).unwrap().slots, 1);
    }

    #[test]
    fn damaged_copies_fall_back_or_are_named() {
        let good = encrypt(PS5, "SARC0000", 1_000, &story("good"));
        let mut torn = encrypt(PS5, "SARC0000", 2_000, &story("torn"));
        torn[HEADER + 3] ^= 1;
        let mut lost = encrypt(PS5, "SARC0001", 2_000, &story("lost"));
        lost[0x20] ^= 1;
        let (fixture, source) = Fixture::new("s.zip", &zip(&[
            ("p/sdimg_SAVEDATASARC0000/SARC0000", &torn),
            ("p/sdimg_sce_bu_SAVEDATASARC0000/SARC0000", &good),
            ("p/sdimg_SAVEDATASARC0001/SARC0001", &lost),
        ]));
        let saves = fixture.unpack(&source).unwrap();
        assert_eq!((saves.slots, saves.skipped), (1, vec!["SARC0001".to_owned()]));
        assert_eq!(decrypt(&fixture.save("SARC0000")).unwrap(), story("good"));

        let (fixture, source) = Fixture::new("s.zip", &zip(&[("SARC0001", &lost)]));
        let error = fixture.unpack(&source).unwrap_err().to_string();
        assert!(error.starts_with("These saves are damaged") && error.ends_with("SARC0001"));
        // Cut short anywhere, a save is refused and never panics.
        for end in 0..good.len() {
            assert!(for_runtime(&good[..end]).is_none());
        }
    }

    #[test]
    fn unusable_sources_explain_what_to_do() {
        let (fixture, source) = Fixture::new("s.zip", &zip(&[("PPSA/sdimg_SAVEDATASARC0000", b"sealed..")]));
        assert!(fixture.unpack(&source).unwrap_err().to_string().contains("still encrypted"));
        let (fixture, source) = Fixture::new("notes.txt", b"nothing here");
        assert!(fixture.unpack(&source).unwrap_err().to_string().starts_with("No PS5 or Xbox"));
        let (fixture, source) = Fixture::new("broken.zip", b"PK not really");
        assert!(fixture.unpack(&source).is_err());
    }

    #[test]
    fn a_wrapped_save_is_used_unless_its_readable_copy_was_edited() {
        let save = encrypt(PS5, "SARC0000", 1_000, &story("mine"));
        let wrapped = slayer("SARC0000", &save);
        for (copy, ok) in [
            ([story("mine"), vec![0; 40]].concat(), true),
            (b"{\"CodeSaveBlocks\":[\"mine\"]}".to_vec(), true),
            (story("more money"), false),
            (b"{\"CodeSaveBlocks\":[\"more\"]}".to_vec(), false),
        ] {
            let (fixture, source) = Fixture::new("s.zip", &zip(&[("d/chives.dat", &wrapped), ("d/SARC0000", &copy)]));
            let result = fixture.unpack(&source);
            assert_eq!(result.is_ok(), ok, "{result:?}");
            if ok {
                assert_eq!(decrypt(&fixture.save("SARC0000")).unwrap(), story("mine"));
            }
        }
    }

    /// Set FANTAA_REAL_SAVES to a copy of a data folder. Each retail save is
    /// disguised as a PS5 export and has to come back byte for byte.
    #[test]
    #[ignore = "needs a copy of real saves"]
    fn real_saves_survive_a_round_trip() {
        let root = std::path::PathBuf::from(std::env::var_os("FANTAA_REAL_SAVES").unwrap());
        let found = super::super::inventory(&root.join(TITLE).join("saves"));
        let mut exported = Vec::new();
        let mut originals = BTreeMap::new();
        for (slot, storage) in &found.slots {
            let dir = storage.version.as_ref().unwrap();
            let save = fs::read(dir.join("0")).unwrap();
            assert!(decrypt(&save).is_some(), "{}", slot.name);
            assert_eq!(save_header(&save), fs::read(dir.join("1")).unwrap(), "{}", slot.name);
            let mut ps5 = save[..header(&save).unwrap().stored - TAG].to_vec();
            put_u32(&mut ps5, 0x04, PS5);
            let checksum = header_checksum(&ps5);
            put_u32(&mut ps5, CHECKSUM, checksum);
            let tag = trailer(&ps5);
            ps5.extend_from_slice(&tag);
            exported.push((format!("P/sdimg_SAVEDATA{0}/{0}", slot.name), ps5));
            originals.insert(slot.name.clone(), save);
        }
        let list: Vec<_> = exported.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        let (fixture, source) = Fixture::new("real.zip", &zip(&list));
        let saves = fixture.unpack(&source).unwrap();
        assert_eq!(saves.slots, originals.len());
        for (slot, save) in &originals {
            assert!(fixture.save(slot) == *save, "{slot} differs");
        }
        println!("{} real saves, newest {:?}", saves.slots, saves.newest);
    }
}
