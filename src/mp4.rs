//! Joins a video's picture and its sound, which YouTube sends as two files, into one ordinary
//! MP4. Nothing is decoded or made again: the coded pictures and sounds are copied as they are.
//! Reads fragmented MP4, WebM with VP9, and HLS pieces (MPEG-TS with H.264, AAC with ADTS).

use std::io::{Read, Seek, SeekFrom, Write};

use anyhow::{Context as _, ensure};

/// One coded picture, or a few hundredths of a second of sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// Where in its file, and how long.
    pub at: u64,
    pub len: u32,
    /// How long it lasts, and how much later than decoded it's shown, in the track's units.
    pub dur: u32,
    pub later: i32,
    /// Can be started from.
    pub key: bool,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub sound: bool,
    /// Units per second.
    pub scale: u32,
    /// What it's coded in and how: the sample description, a whole box.
    pub entry: Vec<u8>,
    pub samples: Vec<Sample>,
    /// Units at its start that are there to be left out.
    pub skip: u32,
}

impl Track {
    fn length(&self) -> u64 {
        self.samples.iter().map(|s| u64::from(s.dur)).sum()
    }

    /// Its picture's width and height.
    fn size(&self) -> (u16, u16) {
        let two = |at: usize| self.entry.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        if self.sound { (0, 0) } else { (two(32), two(34)) }
    }
}

// ------------------------------------------------------------------------------- reading MP4

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

/// The boxes in `b`: each one's name, where it starts, and what's in it.
fn boxes(b: &[u8]) -> impl Iterator<Item = ([u8; 4], usize, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at;
        let name: [u8; 4] = b.get(at + 4..at + 8)?.try_into().ok()?;
        let (head, len) = match be32(b, at)? {
            0 => (8, b.len() - at),
            1 => (16, usize::try_from(be64(b, at + 8)?).ok()?),
            n => (8, n as usize),
        };
        let end = at.checked_add(len).filter(|e| len >= head && *e <= b.len())?;
        at = end;
        Some((name, start, &b[start + head..end]))
    })
}

fn inside<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(b, |b, name| boxes(b).find(|(n, ..)| n == *name).map(|(.., body)| body))
}

/// The one track of a fragmented MP4, all of it in `b`.
pub fn read_mp4(b: &[u8]) -> anyhow::Result<Track> {
    let moov = inside(b, &[b"moov"]).context("no moov")?;
    let trak = inside(moov, &[b"trak"]).context("no track")?;
    let mdhd = inside(trak, &[b"mdia", b"mdhd"]).context("no mdhd")?;
    let scale = be32(mdhd, if mdhd.first() == Some(&1) { 20 } else { 12 }).filter(|s| *s > 0).context("no timescale")?;
    let hdlr = inside(trak, &[b"mdia", b"hdlr"]).context("no hdlr")?;
    let sound = hdlr.get(8..12) == Some(b"soun");
    let stsd = inside(trak, &[b"mdia", b"minf", b"stbl", b"stsd"]).context("no stsd")?;
    let first = be32(stsd, 8).context("no description")? as usize;
    let entry = stsd.get(8..8 + first).context("a short description")?.to_vec();
    ensure!(!entry.get(4..8).is_some_and(|n| n.starts_with(b"enc")), "it's locked");
    let skip = inside(trak, &[b"edts", b"elst"]).and_then(start_of).unwrap_or(0);
    let trex = inside(moov, &[b"mvex", b"trex"]).unwrap_or(&[]);
    let usual = [be32(trex, 12).unwrap_or(0), be32(trex, 16).unwrap_or(0), be32(trex, 20).unwrap_or(0)];
    let mut samples = Vec::new();
    for (_, at, moof) in boxes(b).filter(|(n, ..)| n == b"moof") {
        for (_, _, traf) in boxes(moof).filter(|(n, ..)| n == b"traf") {
            fragment(b.len(), at, traf, usual, sound, &mut samples).context("a damaged fragment")?;
        }
    }
    ensure!(!samples.is_empty(), "nothing in it");
    let first = samples[0].later.max(0) as u32;
    Ok(Track { sound, scale, entry, samples, skip: if sound { skip } else { first } })
}

/// Where an edit list starts playing.
fn start_of(elst: &[u8]) -> Option<u32> {
    let long = elst.first() == Some(&1);
    let step = if long { 20 } else { 12 };
    (0..be32(elst, 4)?.min(8) as usize).find_map(|i| {
        let at = 8 + i * step;
        // -1: nothing plays for a while.
        if long { be64(elst, at + 8).and_then(|t| u32::try_from(t).ok()) } else { be32(elst, at + 4).filter(|t| *t < 1 << 31) }
    })
}

fn fragment(whole: usize, moof_at: usize, traf: &[u8], usual: [u32; 3], sound: bool, out: &mut Vec<Sample>) -> Option<()> {
    let tfhd = inside(traf, &[b"tfhd"])?;
    let flags = be32(tfhd, 0)? & 0xff_ffff;
    let mut at = 8;
    let mut base = moof_at as u64;
    if flags & 1 != 0 {
        base = be64(tfhd, at)?;
        at += 8;
    }
    if flags & 2 != 0 {
        at += 4;
    }
    let mut own = usual;
    for (bit, v) in [8, 0x10, 0x20].into_iter().zip(&mut own) {
        if flags & bit != 0 {
            *v = be32(tfhd, at)?;
            at += 4;
        }
    }
    let mut data = base;
    for (_, _, trun) in boxes(traf).filter(|(n, ..)| n == b"trun") {
        let flags = be32(trun, 0)? & 0xff_ffff;
        let n = be32(trun, 4)?;
        let mut at = 8;
        let mut next = || {
            let v = be32(trun, at);
            at += 4;
            v
        };
        if flags & 1 != 0 {
            data = base.checked_add_signed(i64::from(next()? as i32))?;
        }
        let first = if flags & 4 != 0 { Some(next()?) } else { None };
        for i in 0..n {
            let dur = if flags & 0x100 != 0 { next()? } else { own[0] };
            let len = if flags & 0x200 != 0 { next()? } else { own[1] };
            let mut what = if flags & 0x400 != 0 { next()? } else { own[2] };
            if let Some(f) = first.filter(|_| i == 0) {
                what = f;
            }
            let later = if flags & 0x800 != 0 { next()? as i32 } else { 0 };
            if data.checked_add(u64::from(len))? > whole as u64 || out.len() > 40_000_000 {
                return None;
            }
            out.push(Sample { at: data, len, dur, later, key: sound || what & 0x1_0000 == 0 });
            data += u64::from(len);
        }
    }
    Some(())
}

// ------------------------------------------------------------------------------ reading WebM

/// An EBML number at `at`: it, and how many bytes it takes. An id keeps its marker.
fn vint(b: &[u8], at: usize, id: bool) -> Option<(u64, usize)> {
    let first = *b.get(at)?;
    let n = first.leading_zeros() as usize + 1;
    if n > 8 {
        return None;
    }
    let start = if id { u64::from(first) } else { u64::from(first) & ((1u64 << (8 - n)) - 1) };
    Some((b.get(at + 1..at + n)?.iter().fold(start, |v, x| v << 8 | u64::from(*x)), n))
}

/// The VP9 video of a WebM file, all of it in `b`.
pub fn read_webm(b: &[u8]) -> anyhow::Result<Track> {
    let number = |d: &[u8]| d.iter().take(8).fold(0u64, |v, x| v << 8 | u64::from(*x));
    let (mut tick, mut w, mut h, mut cluster) = (1_000_000u64, 0u16, 0u16, 0u64);
    let (mut codec, mut colour, mut times, mut samples) = (Vec::new(), [2u8, 2, 2, 0], Vec::new(), Vec::<Sample>::new());
    let mut at = 0;
    let mut group = None;
    while at < b.len() {
        let (Some((id, n)), Some((len, m))) = (vint(b, at, true), vint(b, at + vint(b, at, true).map_or(1, |v| v.1), false)) else { break };
        let from = at + n + m;
        // Stepped into, so a length that isn't known doesn't matter: the segment, a cluster, the
        // tracks, a track, its picture, its colours, a group of blocks.
        if matches!(id, 0x1853_8067 | 0x1F43_B675 | 0x1549_A966 | 0x1654_AE6B | 0xAE | 0xE0 | 0x55B0 | 0xA0) {
            if id == 0xA0 {
                group = Some(samples.len());
            }
            at = from;
            continue;
        }
        let end = from.checked_add(usize::try_from(len)?).filter(|e| *e <= b.len()).context("a cut off file")?;
        let d = &b[from..end];
        match id {
            0x2A_D7B1 => tick = number(d).max(1),
            0x86 => codec = d.to_vec(),
            0xB0 => w = number(d) as u16,
            0xBA => h = number(d) as u16,
            0x55BB => colour[0] = number(d) as u8,
            0x55BA => colour[1] = number(d) as u8,
            0x55B1 => colour[2] = number(d) as u8,
            0x55B9 => colour[3] = u8::from(number(d) == 2),
            0xE7 => cluster = number(d),
            0xA1 | 0xA3 => {
                let (_, n) = vint(d, 0, false).context("a damaged block")?;
                let head = d.get(n..n + 3).context("a damaged block")?;
                ensure!(head[2] & 6 == 0, "blocks tied together");
                times.push(cluster.saturating_add_signed(i64::from(i16::from_be_bytes([head[0], head[1]]))));
                samples.push(Sample { at: (from + n + 3) as u64, len: (d.len() - n - 3) as u32, dur: 0, later: 0, key: id == 0xA1 || head[2] & 0x80 != 0 });
            }
            // It leans on another picture.
            0xFB => {
                if let Some(s) = group.and_then(|g| samples.get_mut(g)) {
                    s.key = false;
                }
            }
            _ => {}
        }
        at = end;
    }
    ensure!(codec.starts_with(b"V_VP9"), "not VP9");
    ensure!(!samples.is_empty(), "nothing in it");
    last(&times, &mut samples);
    let scale = u32::try_from(1_000_000_000 / tick)?.max(1);
    let first = &b[samples[0].at as usize..][..samples[0].len as usize];
    let seconds = samples.iter().map(|s| u64::from(s.dur)).sum::<u64>() as f64 / f64::from(scale);
    let entry = vp09(first, (w, h), samples.len() as f64 / seconds.max(0.001), colour);
    Ok(Track { sound: false, scale, entry, samples, skip: 0 })
}

/// How long each of `samples` lasts, from when they're decoded.
fn last(times: &[u64], samples: &mut [Sample]) {
    for i in 0..samples.len() {
        samples[i].dur = match times.get(i + 1) {
            Some(next) => next.saturating_sub(times[i]).min(u64::from(u32::MAX >> 4)) as u32,
            None => i.checked_sub(1).map_or(1, |p| samples[p].dur),
        };
    }
}

fn vp09(frame: &[u8], (w, h): (u16, u16), fps: f64, [primaries, transfer, matrix, full]: [u8; 4]) -> Vec<u8> {
    // The frame's first byte: two set bits, the profile's low bit and its high one.
    let b = frame.first().copied().unwrap_or(0x80);
    let profile = b >> 5 & 1 | (b >> 4 & 1) << 1;
    // Profile 2 is 10 or 12 bits, said right after the sync code.
    let depth = if profile < 2 { 8 } else if frame.get(4).is_some_and(|b| b & 0x80 != 0) { 12 } else { 10 };
    let rate = f64::from(w) * f64::from(h) * fps;
    let level = [(829_440.0, 10), (2_764_800.0, 11), (4_608_000.0, 20), (9_216_000.0, 21), (20_736_000.0, 30), (36_864_000.0, 31), (83_558_400.0, 40), (160_432_128.0, 41), (311_951_360.0, 50), (588_251_136.0, 51), (1_176_502_272.0, 52), (1_176_502_273.0, 60)];
    let level = level.iter().find(|(most, _)| rate <= *most).map_or(61, |l| l.1);
    // The colours not said are what sort of picture it is.
    let known = |v: u8| if v == 2 || v == 0 { 1 } else { v };
    let sampling = if profile & 1 == 1 { 3 } else { 1 };
    let vpcc = full_box(b"vpcC", 1, 0, &[profile, level, depth << 4 | sampling << 1 | full, known(primaries), known(transfer), known(matrix), 0, 0]);
    let colr = mp4_box(b"colr", &[b"nclx", &[0, known(primaries), 0, known(transfer), 0, known(matrix), full << 7]]);
    picture_entry(b"vp09", w, h, &[&vpcc, &colr])
}

fn picture_entry(name: &[u8; 4], w: u16, h: u16, rest: &[&[u8]]) -> Vec<u8> {
    let mut head = [0u8; 78];
    head[7] = 1;
    head[24..26].copy_from_slice(&w.to_be_bytes());
    head[26..28].copy_from_slice(&h.to_be_bytes());
    // 72 dots an inch both ways, one picture a sample, 24 bits of colour.
    head[29] = 0x48;
    head[33] = 0x48;
    head[41] = 1;
    head[75] = 0x18;
    head[76..78].copy_from_slice(&[0xff, 0xff]);
    mp4_box(name, &[&[&head[..]], rest].concat())
}

// ------------------------------------------------------------------------------- reading HLS

/// The pieces of an HLS stream as they come, put one after another in a file to be joined from.
pub struct Pieces<W> {
    out: W,
    at: u64,
    size: (u16, u16),
    /// What H.264 needs before any picture.
    sets: [Vec<u8>; 2],
    /// AAC's rate and channels, as ADTS says them.
    aac: Option<[u8; 2]>,
    times: Vec<u64>,
    samples: Vec<Sample>,
}

const RATES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];

impl<W: Write> Pieces<W> {
    pub fn new(out: W, size: (u16, u16)) -> Self {
        Self { out, at: 0, size, sets: Default::default(), aac: None, times: Vec::new(), samples: Vec::new() }
    }

    pub fn add(&mut self, piece: &[u8]) -> anyhow::Result<()> {
        if piece.len() >= 188 && piece.len().is_multiple_of(188) && piece.iter().step_by(188).all(|b| *b == 0x47) { self.transport(piece) } else { self.sounds(piece) }
    }

    fn put(&mut self, data: &[u8], key: bool, later: i32) -> anyhow::Result<()> {
        self.out.write_all(data)?;
        self.samples.push(Sample { at: self.at, len: data.len() as u32, dur: 0, later, key });
        self.at += data.len() as u64;
        Ok(())
    }

    /// AAC in ADTS, after an ID3 tag with its time.
    fn sounds(&mut self, b: &[u8]) -> anyhow::Result<()> {
        let mut at = 0;
        while b.get(at..at + 3) == Some(b"ID3") {
            let size = b.get(at + 6..at + 10).context("a cut off tag")?;
            at += 10 + size.iter().fold(0usize, |n, x| n << 7 | usize::from(x & 0x7f));
        }
        while at < b.len() {
            let h = b.get(at..at + 7).context("a cut off sound")?;
            ensure!(h[0] == 0xff && h[1] & 0xf6 == 0xf0 && h[6] & 3 == 0, "not AAC");
            let len = usize::from(h[3] & 3) << 11 | usize::from(h[4]) << 3 | usize::from(h[5] >> 5);
            let head = if h[1] & 1 == 1 { 7 } else { 9 };
            // Its kind, rate and channels, put the way MP4 has them.
            let (kind, rate, channels) = ((h[2] >> 6) + 1, h[2] >> 2 & 15, (h[2] & 1) << 2 | h[3] >> 6);
            ensure!(usize::from(rate) < RATES.len() && channels > 0, "not AAC");
            self.aac.get_or_insert([kind << 3 | rate >> 1, (rate & 1) << 7 | channels << 3]);
            let data = b.get(at + head..at + len).context("a cut off sound")?;
            self.put(data, true, 0)?;
            at += len;
        }
        Ok(())
    }

    /// H.264 in an MPEG transport stream.
    fn transport(&mut self, b: &[u8]) -> anyhow::Result<()> {
        let mut pid = None;
        let mut picture: Option<Vec<u8>> = None;
        for p in b.as_chunks::<188>().0 {
            let this = u16::from(p[1] & 0x1f) << 8 | u16::from(p[2]);
            let from = if p[3] & 0x20 != 0 { 5 + usize::from(p[4]) } else { 4 };
            if p[3] & 0x10 == 0 || from >= 188 {
                continue;
            }
            let data = &p[from..];
            let starts = p[1] & 0x40 != 0;
            if starts && pid.is_none() && data.len() > 3 && data[..3] == [0, 0, 1] && data[3] & 0xf0 == 0xe0 {
                pid = Some(this);
            }
            if pid != Some(this) {
                continue;
            }
            if starts && let Some(done) = picture.replace(Vec::new()) {
                self.picture(&done)?;
            }
            if let Some(so_far) = &mut picture {
                so_far.extend_from_slice(data);
            }
        }
        self.picture(&picture.context("no picture in it")?)
    }

    fn picture(&mut self, pes: &[u8]) -> anyhow::Result<()> {
        ensure!(pes.len() > 14 && pes[7] & 0x80 != 0, "a picture without a time");
        let time = |at: usize| pes.get(at..at + 5).map(|t| u64::from(t[0] >> 1 & 7) << 30 | u64::from(t[1]) << 22 | u64::from(t[2] >> 1) << 15 | u64::from(t[3]) << 7 | u64::from(t[4] >> 1));
        let shown = time(9).context("a cut off picture")?;
        let decoded = if pes[7] & 0x40 != 0 { time(14).context("a cut off picture")? } else { shown };
        let (mut out, mut key) = (Vec::with_capacity(pes.len()), false);
        for unit in units(pes.get(9 + usize::from(pes[8])..).context("a cut off picture")?) {
            match unit[0] & 31 {
                7 => self.sets[0] = if self.sets[0].is_empty() { unit.to_vec() } else { std::mem::take(&mut self.sets[0]) },
                8 => self.sets[1] = if self.sets[1].is_empty() { unit.to_vec() } else { std::mem::take(&mut self.sets[1]) },
                9 | 12 => {}
                kind => {
                    key |= kind == 5;
                    out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
                    out.extend_from_slice(unit);
                }
            }
        }
        // It goes round after 26 hours.
        let mut later = shown as i64 - decoded as i64;
        if later < -(1 << 32) {
            later += 1 << 33;
        }
        let turns = self.times.last().map_or(0, |t| (t >> 33) + u64::from((t & ((1 << 33) - 1)) > decoded + (1 << 32)));
        self.times.push(decoded + (turns << 33));
        self.put(&out, key, later as i32)
    }

    pub fn done(mut self) -> anyhow::Result<Track> {
        self.out.flush()?;
        ensure!(!self.samples.is_empty(), "nothing in it");
        if let Some(aac) = self.aac {
            self.samples.iter_mut().for_each(|s| s.dur = 1024);
            let rate = RATES[usize::from((aac[0] & 7) << 1 | aac[1] >> 7)];
            return Ok(Track { sound: true, scale: rate, entry: mp4a(aac, rate), samples: self.samples, skip: 0 });
        }
        let [sps, pps] = &self.sets;
        ensure!(sps.len() > 4 && !pps.is_empty(), "no parameters with the pictures");
        last(&self.times, &mut self.samples);
        let long = |b: &[u8]| (b.len() as u16).to_be_bytes();
        let avcc = mp4_box(b"avcC", &[&[1, sps[1], sps[2], sps[3], 0xff, 0xe1], &long(sps), sps, &[1], &long(pps), pps]);
        let skip = self.samples[0].later.max(0) as u32;
        Ok(Track { sound: false, scale: 90_000, entry: picture_entry(b"avc1", self.size.0, self.size.1, &[&avcc]), samples: self.samples, skip })
    }
}

/// The pieces between start codes, without them.
fn units(b: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).map(|s| s - 3).chain([b.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(from, to)| {
            let u = &b[*from..to];
            // Zeros before the next one's start code aren't its own.
            &u[..u.iter().rposition(|x| *x != 0).map_or(0, |n| n + 1)]
        })
        .filter(|u| !u.is_empty())
        .collect()
}

fn mp4a(aac: [u8; 2], rate: u32) -> Vec<u8> {
    let channels = aac[1] >> 3 & 15;
    let mut head = [0u8; 28];
    head[7] = 1;
    head[17] = channels;
    head[19] = 16;
    head[24..26].copy_from_slice(&(rate as u16).to_be_bytes());
    // What it is, how it's decoded, and the two bytes ADTS said.
    let esds = full_box(b"esds", 0, 0, &[3, 25, 0, 0, 0, 4, 17, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5, 2, aac[0], aac[1], 6, 1, 2]);
    mp4_box(b"mp4a", &[&head, &esds])
}

// ----------------------------------------------------------------------------------- writing

fn mp4_box(name: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let len = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut b = Vec::with_capacity(len);
    b.extend_from_slice(&(len as u32).to_be_bytes());
    b.extend_from_slice(name);
    parts.iter().for_each(|p| b.extend_from_slice(p));
    b
}

fn full_box(name: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    mp4_box(name, &[&(u32::from(version) << 24 | flags).to_be_bytes(), body])
}

fn words(w: impl IntoIterator<Item = u32>) -> Vec<u8> {
    w.into_iter().flat_map(u32::to_be_bytes).collect()
}

/// Values as how many of each come one after another.
fn runs(values: impl Iterator<Item = u32>) -> Vec<u8> {
    let mut all: Vec<[u32; 2]> = Vec::new();
    for v in values {
        match all.last_mut() {
            Some(r) if r[1] == v => r[0] += 1,
            _ => all.push([1, v]),
        }
    }
    [words([all.len() as u32]), words(all.into_iter().flatten())].concat()
}

/// Samples of one track that follow each other in the file.
struct Chunk {
    track: usize,
    from: usize,
    to: usize,
    /// Where they go, from the start of all of them.
    at: u64,
    bytes: u64,
}

/// Half a second of each track after the other, so neither has to be looked for far away.
fn chunks(tracks: &[Track]) -> (Vec<Chunk>, u64) {
    let mut next = vec![(0usize, 0u64); tracks.len()];
    let (mut all, mut at) = (Vec::new(), 0);
    loop {
        let when = |i: usize| next[i].1 as f64 / f64::from(tracks[i].scale);
        let Some(i) = (0..tracks.len()).filter(|i| next[*i].0 < tracks[*i].samples.len()).min_by(|a, b| when(*a).total_cmp(&when(*b))) else { break };
        let (from, start) = next[i];
        let (mut to, mut time, mut bytes) = (from, start, 0);
        while let Some(s) = tracks[i].samples.get(to).filter(|_| to == from || time - start < u64::from(tracks[i].scale / 2)) {
            (to, time, bytes) = (to + 1, time + u64::from(s.dur), bytes + u64::from(s.len));
        }
        next[i] = (to, time);
        all.push(Chunk { track: i, from, to, at, bytes });
        at += bytes;
    }
    (all, at)
}

/// What a file says it is.
#[derive(Default)]
pub struct Tags<'a> {
    pub title: &'a str,
    pub channel: &'a str,
    pub link: &'a str,
}

const MILLI: u64 = 1000;

fn moov(tracks: &[Track], chunks: &[Chunk], base: u64, tags: &Tags) -> Vec<u8> {
    let upright = words([0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000]);
    // Pictures shown later than decoded all are by as much: none are lost at the end.
    let long = |t: &Track| t.length().saturating_sub(if t.sound { u64::from(t.skip) } else { 0 }) * MILLI / u64::from(t.scale);
    let longest = tracks.iter().map(long).max().unwrap_or(0) as u32;
    let mut parts = vec![full_box(b"mvhd", 0, 0, &[words([0, 0, MILLI as u32, longest, 0x1_0000, 0x100_0000, 0, 0]), upright.clone(), words([0; 6]), words([tracks.len() as u32 + 1])].concat())];
    for (i, t) in tracks.iter().enumerate() {
        let (w, h) = t.size();
        let ms = long(t) as u32;
        let volume = if t.sound { 0x100_0000 } else { 0 };
        let tkhd = full_box(b"tkhd", 0, 3, &[words([0, 0, i as u32 + 1, 0, ms, 0, 0, u32::from(t.sound), volume]), upright.clone(), words([u32::from(w) << 16, u32::from(h) << 16])].concat());
        let edts = if t.skip > 0 { mp4_box(b"edts", &[&full_box(b"elst", 0, 0, &words([1, ms, t.skip, 0x1_0000]))]) } else { Vec::new() };
        let length = t.length();
        let mdhd = full_box(b"mdhd", 1, 0, &[&[0; 16], &t.scale.to_be_bytes()[..], &length.to_be_bytes(), &[0x55, 0xc4, 0, 0]].concat());
        let (kind, name): (&[u8], &[u8]) = if t.sound { (b"soun", b"Sound\0") } else { (b"vide", b"Video\0") };
        let hdlr = full_box(b"hdlr", 0, 0, &[&[0; 4], kind, &[0; 12], name].concat());
        let head = if t.sound { full_box(b"smhd", 0, 0, &[0; 4]) } else { full_box(b"vmhd", 0, 1, &[0; 8]) };
        let dinf = mp4_box(b"dinf", &[&full_box(b"dref", 0, 0, &[words([1]), full_box(b"url ", 0, 1, &[])].concat())]);
        let mine = || chunks.iter().filter(move |c| c.track == i);
        let mut stbl = vec![full_box(b"stsd", 0, 0, &[&words([1])[..], &t.entry].concat()), full_box(b"stts", 0, 0, &runs(t.samples.iter().map(|s| s.dur)))];
        if t.samples.iter().any(|s| s.later != 0) {
            let version = u8::from(t.samples.iter().any(|s| s.later < 0));
            stbl.push(full_box(b"ctts", version, 0, &runs(t.samples.iter().map(|s| s.later as u32))));
        }
        if t.samples.iter().any(|s| !s.key) {
            let keys: Vec<u32> = t.samples.iter().enumerate().filter(|(_, s)| s.key).map(|(i, _)| i as u32 + 1).collect();
            stbl.push(full_box(b"stss", 0, 0, &[words([keys.len() as u32]), words(keys)].concat()));
        }
        let mut per: Vec<[u32; 3]> = Vec::new();
        for (n, c) in mine().enumerate() {
            let many = (c.to - c.from) as u32;
            if per.last().is_none_or(|p| p[1] != many) {
                per.push([n as u32 + 1, many, 1]);
            }
        }
        stbl.push(full_box(b"stsc", 0, 0, &[words([per.len() as u32]), words(per.into_iter().flatten())].concat()));
        stbl.push(full_box(b"stsz", 0, 0, &[words([0, t.samples.len() as u32]), words(t.samples.iter().map(|s| s.len))].concat()));
        let at: Vec<u8> = mine().flat_map(|c| (base + c.at).to_be_bytes()).collect();
        stbl.push(full_box(b"co64", 0, 0, &[words([mine().count() as u32]), at].concat()));
        let stbl = mp4_box(b"stbl", &[&stbl.concat()]);
        let minf = mp4_box(b"minf", &[&head, &dinf, &stbl]);
        parts.push(mp4_box(b"trak", &[&tkhd, &edts, &mp4_box(b"mdia", &[&mdhd, &hdlr, &minf])]));
    }
    let tag = |name: &[u8; 4], text: &str| if text.is_empty() { Vec::new() } else { mp4_box(name, &[&mp4_box(b"data", &[&words([1, 0]), text.as_bytes()])]) };
    let ilst = mp4_box(b"ilst", &[&tag(b"\xa9nam", tags.title), &tag(b"\xa9ART", tags.channel), &tag(b"\xa9cmt", tags.link)]);
    let about = full_box(b"hdlr", 0, 0, &[&[0; 4][..], b"mdirappl", &[0; 9]].concat());
    parts.push(mp4_box(b"udta", &[&full_box(b"meta", 0, 0, &[about, ilst].concat())]));
    mp4_box(b"moov", &[&parts.concat()])
}

/// Writes `tracks`, each with the file its samples are in, as one MP4. `going` hears how much
/// is written and says whether to go on: `false` if it was stopped.
pub fn write<R: Read + Seek>(tracks: &[Track], files: &mut [R], tags: &Tags, out: &mut impl Write, going: &mut dyn FnMut(u64) -> bool) -> anyhow::Result<bool> {
    let (chunks, bytes) = chunks(tracks);
    let only_sound = tracks.iter().all(|t| t.sound);
    let ftyp = mp4_box(b"ftyp", &[if only_sound { b"M4A " } else { b"isom" }, &[0, 0, 2, 0], b"isomiso2mp41", if only_sound { b"M4A " } else { b"mp42" }]);
    // As long wherever its samples are, so its length says where they go.
    let head = ftyp.len() as u64 + moov(tracks, &chunks, 0, tags).len() as u64 + 16;
    out.write_all(&ftyp)?;
    out.write_all(&moov(tracks, &chunks, head, tags))?;
    out.write_all(&[0, 0, 0, 1])?;
    out.write_all(b"mdat")?;
    out.write_all(&(bytes + 16).to_be_bytes())?;
    let mut buf = Vec::new();
    for c in &chunks {
        let samples = &tracks[c.track].samples[c.from..c.to];
        buf.clear();
        // Most lie one after another: read together.
        for some in samples.chunk_by(|a, b| a.at + u64::from(a.len) == b.at) {
            let many: u64 = some.iter().map(|s| u64::from(s.len)).sum();
            let had = buf.len();
            files[c.track].seek(SeekFrom::Start(some[0].at))?;
            (&mut files[c.track]).take(many).read_to_end(&mut buf)?;
            ensure!((buf.len() - had) as u64 == many, "a file ended early");
        }
        out.write_all(&buf)?;
        if !going(c.at + c.bytes) {
            return Ok(false);
        }
    }
    out.flush()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A fragmented MP4 of `samples` (their bytes, how long, how much later), `per` a fragment.
    fn fragmented(kind: &[u8; 4], entry: &[u8], samples: &[(Vec<u8>, u32, i32)], per: usize) -> Vec<u8> {
        let mdhd = full_box(b"mdhd", 0, 0, &words([0, 0, 1000, 0, 0]));
        let hdlr = full_box(b"hdlr", 0, 0, &[&[0; 4], &kind[..], &[0; 13]].concat());
        let stbl = mp4_box(b"stbl", &[&full_box(b"stsd", 0, 0, &[&words([1])[..], entry].concat())]);
        let trak = mp4_box(b"trak", &[&mp4_box(b"mdia", &[&mdhd, &hdlr, &mp4_box(b"minf", &[&stbl])])]);
        let mut all = mp4_box(b"moov", &[&trak, &mp4_box(b"mvex", &[&full_box(b"trex", 0, 0, &words([1, 1, 0, 0, 0x1_0000]))])]);
        for some in samples.chunks(per) {
            let build = |offset: u32| {
                let each = some.iter().flat_map(|(d, dur, later)| [*dur, d.len() as u32, *later as u32]);
                // The first can be started from.
                let trun = full_box(b"trun", 0, 0x1 | 0x4 | 0x100 | 0x200 | 0x800, &[words([some.len() as u32, offset, 0]), words(each)].concat());
                mp4_box(b"moof", &[&mp4_box(b"traf", &[&full_box(b"tfhd", 0, 0x2_0000, &words([1])), &trun])])
            };
            let len = build(0).len() as u32;
            all.extend(build(len + 8));
            all.extend(mp4_box(b"mdat", &some.iter().map(|s| &s.0[..]).collect::<Vec<_>>()));
        }
        all
    }

    fn made(n: usize, seed: u8, later: i32) -> Vec<(Vec<u8>, u32, i32)> {
        (0..n).map(|i| (vec![seed ^ i as u8; 5 + i % 7], 40, if i % 2 == 0 { later } else { 0 })).collect()
    }

    fn joined(tracks: &[Track], files: &mut [Cursor<Vec<u8>>]) -> Vec<u8> {
        let mut out = Vec::new();
        assert!(write(tracks, files, &Tags { title: "T", ..Default::default() }, &mut out, &mut |_| true).unwrap());
        out
    }

    /// Each track's samples in a file [`write`] made, through its tables.
    fn read_back(b: &[u8]) -> Vec<Vec<Vec<u8>>> {
        let moov = inside(b, &[b"moov"]).unwrap();
        let traks: Vec<_> = boxes(moov).filter(|(n, ..)| n == b"trak").map(|(.., t)| inside(t, &[b"mdia", b"minf", b"stbl"]).unwrap()).collect();
        traks
            .into_iter()
            .map(|stbl| {
                let table = |name| inside(stbl, &[name]).unwrap();
                let (stsz, stsc, co64) = (table(b"stsz"), table(b"stsc"), table(b"co64"));
                let mut out: Vec<Vec<u8>> = Vec::new();
                for c in 0..be32(co64, 4).unwrap() {
                    let mut at = be64(co64, 8 + c as usize * 8).unwrap() as usize;
                    let many = (0..be32(stsc, 4).unwrap() as usize).map(|i| [be32(stsc, 8 + i * 12).unwrap(), be32(stsc, 12 + i * 12).unwrap()]).take_while(|r| r[0] <= c + 1).last().unwrap()[1];
                    for _ in 0..many {
                        let len = be32(stsz, 12 + out.len() * 4).unwrap() as usize;
                        out.push(b[at..at + len].to_vec());
                        at += len;
                    }
                }
                out
            })
            .collect()
    }

    #[test]
    fn a_picture_and_its_sound_come_out_of_one_file_as_they_went_in() {
        let entry = picture_entry(b"avc1", 640, 360, &[]);
        let (pictures, sounds) = (made(100, 1, 80), made(333, 9, 0));
        let files = [fragmented(b"vide", &entry, &pictures, 9), fragmented(b"soun", &mp4a([0x12, 0x10], 44_100), &sounds, 50)];
        let tracks: Vec<Track> = files.iter().map(|f| read_mp4(f).unwrap()).collect();
        assert_eq!((tracks[0].sound, tracks[1].sound, tracks[0].skip, tracks[0].size()), (false, true, 80, (640, 360)));
        assert_eq!(tracks[0].samples.iter().filter(|s| s.key).count(), 12);
        let out = joined(&tracks, &mut files.map(Cursor::new));
        let back = read_back(&out);
        assert_eq!(back[0], pictures.into_iter().map(|s| s.0).collect::<Vec<_>>());
        assert_eq!(back[1], sounds.into_iter().map(|s| s.0).collect::<Vec<_>>());
    }

    #[test]
    fn it_stops_when_told_to() {
        let f = fragmented(b"soun", &mp4a([0x12, 0x10], 44_100), &made(400, 9, 0), 50);
        let t = read_mp4(&f).unwrap();
        assert!(!write(&[t], &mut [Cursor::new(f)], &Tags::default(), &mut Vec::new(), &mut |_| false).unwrap());
    }

    #[test]
    fn hls_sound_is_taken_out_of_its_frames() {
        // AAC-LC, 44.1 kHz, stereo.
        let frame = |n: usize| {
            let len = n + 7;
            let mut f = vec![0xff, 0xf1, 1 << 6 | 4 << 2, 2 << 6 | (len >> 11) as u8, (len >> 3) as u8, (len << 5) as u8 | 0x1f, 0xfc];
            f.resize(len, n as u8);
            f
        };
        let piece = [b"ID3\x04\x00\x00\x00\x00\x00\x02ab".to_vec(), frame(20), frame(31)].concat();
        let mut raw = Vec::new();
        let mut p = Pieces::new(&mut raw, (0, 0));
        p.add(&piece).unwrap();
        p.add(&piece).unwrap();
        assert!(p.add(&piece[..piece.len() - 3]).is_err());
        let t = p.done().unwrap();
        assert_eq!((t.scale, t.samples[1].len, t.samples[1].at, t.samples[2].at), (44_100, 31, 20, 51));
        assert_eq!(&raw[20..22], &[31, 31]);
    }

    #[test]
    fn damaged_files_are_refused_and_never_panic() {
        let whole = fragmented(b"vide", &picture_entry(b"avc1", 64, 36, &[]), &made(30, 1, 80), 9);
        for n in 0..whole.len() {
            let _ = read_mp4(&whole[..n]);
            let _ = read_webm(&whole[n..]);
            let mut bad = whole.clone();
            bad[n] ^= 0xff;
            let _ = read_mp4(&bad);
        }
        assert!(read_mp4(b"<html>").is_err() && read_webm(b"<html>").is_err());
    }

    /// Joins what ffmpeg made in FLICK_MEDIA, for it to be played and compared:
    /// `FLICK_MEDIA=/tmp/media cargo test real_media -- --ignored`
    #[test]
    #[ignore]
    fn real_media() {
        let dir = std::path::PathBuf::from(std::env::var("FLICK_MEDIA").unwrap());
        let get = |n: &str| std::fs::read(dir.join(n)).unwrap();
        let sound = get("aac.m4a");
        for name in ["h264.mp4", "av1.mp4", "vp9.webm", "hdr.webm"] {
            let v = get(name);
            let t = if name.ends_with("webm") { read_webm(&v) } else { read_mp4(&v) }.unwrap();
            let out = joined(&[t, read_mp4(&sound).unwrap()], &mut [Cursor::new(v), Cursor::new(sound.clone())]);
            std::fs::write(dir.join(format!("out-{name}.mp4")), out).unwrap();
        }
        let pieces = |size, names: [&str; 3]| {
            let mut raw = Vec::new();
            let mut p = Pieces::new(&mut raw, size);
            names.iter().for_each(|n| p.add(&get(n)).unwrap());
            (p.done().unwrap(), raw)
        };
        let ((v, vb), (a, ab)) = (pieces((640, 360), ["v0.ts", "v1.ts", "v2.ts"]), pieces((0, 0), ["a0.aac", "a1.aac", "a2.aac"]));
        std::fs::write(dir.join("out-hls.mp4"), joined(&[v, a], &mut [Cursor::new(vb), Cursor::new(ab)])).unwrap();
        std::fs::write(dir.join("out-sound.m4a"), joined(&[read_mp4(&sound).unwrap()], &mut [Cursor::new(sound)])).unwrap();
    }
}
