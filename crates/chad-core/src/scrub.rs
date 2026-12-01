//! Strips metadata (EXIF, XMP, comments, video location) from uploads
//! (D115), so a photo's location never leaves the device whatever chadd does
//! with it. Only container parts are dropped; media is never re-encoded.

use std::ops::Range;

/// `bytes` without metadata, keeping only the EXIF orientation. Files it
/// can't parse, and types it doesn't know, come back unchanged.
pub fn strip(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.get(4..8) == Some(b"ftyp") {
        if let Some(zero) = bmff(&bytes) {
            for (r, rename) in zero {
                if let Some(at) = rename {
                    bytes[at..at + 4].copy_from_slice(b"free");
                }
                bytes[r].fill(0);
            }
        }
        return bytes;
    }
    let out = if bytes.starts_with(&[0xFF, 0xD8]) {
        jpeg(&bytes)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        webp(&bytes)
    } else if bytes.starts_with(PNG) {
        png(&bytes)
    } else if bytes.starts_with(b"GIF8") {
        gif(&bytes)
    } else {
        None
    };
    out.unwrap_or(bytes)
}

fn gif(b: &[u8]) -> Option<Vec<u8>> {
    let table = |flags: u8| {
        if flags & 0x80 != 0 {
            3 << ((flags & 7) + 1)
        } else {
            0
        }
    };
    let mut i = 13 + table(*b.get(10)?);
    let mut out = b.get(..i)?.to_vec();
    loop {
        let start = i;
        let keep = match *b.get(i)? {
            0x3B => {
                out.push(0x3B); // trailer; anything after it is dropped
                return Some(out);
            }
            0x21 => {
                let label = *b.get(i + 1)?;
                let app = b.get(i + 3..i + 14);
                i = sub_blocks(b, i + 2)?;
                match label {
                    0xFE => false, // comment
                    // Application data (XMP and the like), except looping.
                    0xFF => matches!(app, Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0")),
                    _ => true,
                }
            }
            0x2C => {
                // Image descriptor, local colour table, LZW code size, data.
                i = sub_blocks(b, i + 11 + table(*b.get(i + 9)?))?;
                true
            }
            _ => return None,
        };
        if keep {
            out.extend_from_slice(&b[start..i]);
        }
    }
}

/// The end of the GIF sub-block chain starting at `i`.
fn sub_blocks(b: &[u8], mut i: usize) -> Option<usize> {
    loop {
        let n = *b.get(i)? as usize;
        i += 1 + n;
        if n == 0 {
            return Some(i);
        }
    }
}

/// An ISO-BMFF box: its type, where its header starts, its body, and its end.
struct Bx {
    ty: [u8; 4],
    start: usize,
    body: usize,
    end: usize,
}

fn boxes(b: &[u8], mut i: usize, end: usize) -> Option<Vec<Bx>> {
    let mut v = Vec::new();
    while i < end {
        let mut r = Rd { b, i, end };
        let size = r.n(4)? as usize;
        r.n(4)?;
        let ty = b[i + 4..i + 8].try_into().ok()?;
        let len = match size {
            0 => end - i,
            1 => usize::try_from(r.n(8)?).ok()?,
            n => n,
        };
        let body = r.i;
        let stop = i.checked_add(len).filter(|&e| e <= end && e >= body)?;
        v.push(Bx {
            ty,
            start: i,
            body,
            end: stop,
        });
        i = stop;
    }
    Some(v)
}

/// What to zero in an MP4/MOV/HEIC file, and where a box type becomes `free`.
/// Nothing moves, so the sample offsets in `stco`/`co64`/`iloc` stay valid.
fn bmff(b: &[u8]) -> Option<Vec<(Range<usize>, Option<usize>)>> {
    let top = boxes(b, 0, b.len())?;
    let ftyp = top.first()?;
    // Images keep their top-level `meta`: it holds the picture's structure.
    let heif = b[ftyp.body..ftyp.end]
        .as_chunks::<4>()
        .0
        .iter()
        .any(|c| matches!(c, b"mif1" | b"msf1" | b"heic" | b"heix" | b"avif"));
    let mut zero = Vec::new();
    let mut neuter = |bx: &Bx| zero.push((bx.body..bx.end, Some(bx.start + 4)));
    let mut items = Vec::new();
    for bx in &top {
        match &bx.ty {
            b"meta" if heif => items.extend(heif_items(b, bx)?),
            b"meta" | b"udta" | b"uuid" => neuter(bx),
            b"moov" => {
                // Location lives in `udta` (Android, ©xyz/loci) or `meta`
                // (Apple's keys), at movie or track level.
                for c in boxes(b, bx.body, bx.end)? {
                    match &c.ty {
                        b"meta" | b"udta" | b"uuid" => neuter(&c),
                        b"trak" => boxes(b, c.body, c.end)?
                            .iter()
                            .filter(|t| matches!(&t.ty, b"meta" | b"udta" | b"uuid"))
                            .for_each(&mut neuter),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    zero.extend(items);
    Some(zero)
}

/// The bytes of a HEIF's `Exif` and `mime` (XMP) items, and their types,
/// which become `free` so readers skip the zeroed data. Rotation is in the
/// `irot`/`imir` properties, not EXIF, so nothing needs keeping.
fn heif_items(b: &[u8], meta: &Bx) -> Option<Vec<(Range<usize>, Option<usize>)>> {
    let mut out = Vec::new();
    let kids = boxes(b, meta.body + 4, meta.end)?;
    let find = |ty: &[u8; 4]| kids.iter().find(|k| &k.ty == ty);
    let mut ids = Vec::new();
    if let Some(iinf) = find(b"iinf") {
        let count = if *b.get(iinf.body)? == 0 { 2 } else { 4 };
        for e in boxes(b, iinf.body + 4 + count, iinf.end)? {
            let mut r = Rd {
                b,
                i: e.body,
                end: e.end,
            };
            let v = r.n(4)? >> 24;
            if e.ty != *b"infe" || v < 2 {
                continue;
            }
            let id = r.n(if v == 2 { 2 } else { 4 })?;
            r.n(2)?;
            if matches!(b.get(r.i..r.i + 4), Some(b"Exif" | b"mime")) {
                ids.push(id);
                out.push((r.i..r.i, Some(r.i)));
            }
        }
    }
    let (Some(iloc), false) = (find(b"iloc"), ids.is_empty()) else {
        return Some(out);
    };
    let idat = find(b"idat").map(|d| d.body..d.end);
    let mut r = Rd {
        b,
        i: iloc.body,
        end: iloc.end,
    };
    let v = r.n(4)? >> 24;
    let x = r.n(1)? as u8;
    let y = r.n(1)? as u8;
    let (os, ls, bs, is) = (x >> 4, x & 15, y >> 4, if v >= 1 { y & 15 } else { 0 });
    if os + ls + is == 0 {
        return None; // extents that take no bytes would let a count spin forever
    }
    let wide = if v < 2 { 2 } else { 4 };
    for _ in 0..r.n(wide)? {
        let id = r.n(wide)?;
        let method = if v >= 1 { r.n(2)? & 15 } else { 0 };
        r.n(2)?;
        let base = r.n(bs)?;
        for _ in 0..r.n(2)? {
            r.n(is)?;
            let (off, len) = (r.n(os)?, r.n(ls)?);
            if !ids.contains(&id) {
                continue;
            }
            let within = match method {
                0 => 0..b.len(),
                1 => idat.clone()?,
                _ => continue, // data made from other items, zeroed with them
            };
            let start = usize::try_from(base.checked_add(off)?)
                .ok()?
                .checked_add(within.start)?;
            let end = match len {
                0 => within.end, // to the end, per the spec
                n => start.checked_add(usize::try_from(n).ok()?)?,
            };
            if start > end || end > within.end {
                return None;
            }
            out.push((start..end, None));
        }
    }
    Some(out)
}

/// Reads big-endian numbers of 0–8 bytes, never past `end`.
struct Rd<'a> {
    b: &'a [u8],
    i: usize,
    end: usize,
}

impl Rd<'_> {
    fn n(&mut self, size: u8) -> Option<u64> {
        let stop = self
            .i
            .checked_add(size as usize)
            .filter(|&e| e <= self.end)?;
        let v = self
            .b
            .get(self.i..stop)?
            .iter()
            .fold(0u64, |a, &x| a << 8 | x as u64);
        self.i = stop;
        Some(v)
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = b[..2].to_vec();
    let mut i = 2;
    let (mut orient, mut exif_at) = (None, None);
    loop {
        if *b.get(i)? != 0xFF {
            return None;
        }
        while *b.get(i + 1)? == 0xFF {
            i += 1; // fill bytes
        }
        let m = b[i + 1];
        if m == 0xD9 {
            // Anything after EOI is dropped: phones append MPF images there,
            // each with its own EXIF.
            out.extend_from_slice(&[0xFF, 0xD9]);
            break;
        }
        if (0xD0..=0xD7).contains(&m) || m == 0x01 {
            out.extend_from_slice(&b[i..i + 2]);
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]) as usize;
        if len < 2 {
            return None;
        }
        let end = i + 2 + len;
        let seg = b.get(i..end)?;
        let data = &seg[4..];
        let keep = match m {
            0xE1 => {
                if let Some(tiff) = data.strip_prefix(b"Exif\0\0") {
                    orient = orient.or(orientation(tiff));
                    exif_at.get_or_insert(out.len());
                }
                false
            }
            // JFIF, ICC profile and Adobe (colour transform) affect rendering.
            0xE0 | 0xEE => true,
            0xE2 => data.starts_with(b"ICC_PROFILE\0"),
            0xE3..=0xEF | 0xFE => false,
            _ => true,
        };
        if keep {
            out.extend_from_slice(seg);
        }
        i = end;
        if m == 0xDA {
            // Entropy-coded data runs to the next marker that isn't a
            // stuffed 0xFF or a restart marker.
            let start = i;
            loop {
                i += b.get(i..)?.iter().position(|&x| x == 0xFF)?;
                let n = *b.get(i + 1)?;
                if n == 0x00 || (0xD0..=0xD7).contains(&n) {
                    i += 2;
                } else {
                    break;
                }
            }
            out.extend_from_slice(&b[start..i]);
        }
    }
    if let (Some(o), Some(at)) = (orient, exif_at) {
        let mut app1 = vec![0xFF, 0xE1];
        app1.extend_from_slice(&(2 + 6 + 26u16).to_be_bytes());
        app1.extend_from_slice(b"Exif\0\0");
        app1.extend_from_slice(&tiff(o));
        out.splice(at..at, app1);
    }
    Some(out)
}

fn webp(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = b[..12].to_vec();
    let mut i = 12;
    let (mut orient, mut vp8x) = (None, None);
    while i < b.len() {
        let id = b.get(i..i + 4)?;
        let len = u32::from_le_bytes(b.get(i + 4..i + 8)?.try_into().ok()?) as usize;
        let end = (i + 8).checked_add(len)?;
        let data = b.get(i + 8..end)?;
        let padded = (end + (len & 1)).min(b.len());
        match id {
            b"EXIF" => {
                orient = orient.or(orientation(data.strip_prefix(b"Exif\0\0").unwrap_or(data)))
            }
            b"XMP " => {}
            _ => {
                if id == b"VP8X" && len >= 10 {
                    vp8x = Some(out.len() + 8);
                }
                out.extend_from_slice(&b[i..padded]);
                if len & 1 == 1 && padded == end {
                    out.push(0);
                }
            }
        }
        i = padded;
    }
    // Only an extended (VP8X) file can carry EXIF at all.
    if let Some(flags) = vp8x {
        out[flags] &= !0x0C; // EXIF and XMP present
        if let Some(o) = orient {
            out[flags] |= 0x08;
            out.extend_from_slice(b"EXIF");
            out.extend_from_slice(&26u32.to_le_bytes());
            out.extend_from_slice(&tiff(o));
        }
    }
    let size = u32::try_from(out.len() - 8).ok()?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Some(out)
}

fn png(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = PNG.to_vec();
    let mut i = PNG.len();
    loop {
        let len = u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
        let end = (i + 12).checked_add(len)?;
        let chunk = b.get(i..end)?;
        let ty = &chunk[4..8];
        // shortcut: drops eXIf orientation too; phones don't save photos as PNG.
        if !matches!(ty, b"eXIf" | b"tEXt" | b"zTXt" | b"iTXt" | b"tIME") {
            out.extend_from_slice(chunk);
        }
        i = end;
        if ty == b"IEND" {
            return Some(out);
        }
    }
}

/// The orientation (2..=8) from a TIFF-format EXIF block's first IFD.
fn orientation(t: &[u8]) -> Option<u16> {
    let le = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| {
        let s: [u8; 2] = t.get(o..o.checked_add(2)?)?.try_into().ok()?;
        Some(if le {
            u16::from_le_bytes(s)
        } else {
            u16::from_be_bytes(s)
        })
    };
    let u32_at = |o: usize| {
        let s: [u8; 4] = t.get(o..o + 4)?.try_into().ok()?;
        Some(if le {
            u32::from_le_bytes(s)
        } else {
            u32::from_be_bytes(s)
        })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    (0..n)
        .find_map(|k| {
            let e = ifd.checked_add(2 + 12 * k)?;
            (u16_at(e)? == 0x0112 && u16_at(e + 2)? == 3)
                .then(|| u16_at(e + 8))
                .flatten()
        })
        .filter(|o| (2..=8).contains(o))
}

/// A 26-byte big-endian TIFF block holding only `Orientation = o`.
fn tiff(o: u16) -> [u8; 26] {
    let mut t = [0u8; 26];
    t[..8].copy_from_slice(b"MM\0\x2a\0\0\0\x08");
    t[8..10].copy_from_slice(&1u16.to_be_bytes());
    t[10..18].copy_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1]);
    t[18..20].copy_from_slice(&o.to_be_bytes());
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(m: u8, data: &[u8]) -> Vec<u8> {
        let mut s = vec![0xFF, m];
        s.extend_from_slice(&(data.len() as u16 + 2).to_be_bytes());
        s.extend_from_slice(data);
        s
    }

    fn exif(o: u16) -> Vec<u8> {
        // Little-endian, a GPS pointer entry first, then orientation.
        let mut t = b"II\x2a\0\x08\0\0\0\x02\0".to_vec();
        t.extend_from_slice(&[0x25, 0x88, 4, 0, 1, 0, 0, 0, 0x26, 0, 0, 0]);
        t.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0]);
        t.extend_from_slice(&o.to_le_bytes());
        t.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        t.extend_from_slice(b"GPS 51.5N 0.12W");
        t
    }

    fn sample_jpeg(o: u16) -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8];
        j.extend(seg(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"));
        j.extend(seg(0xE1, &[b"Exif\0\0".as_slice(), &exif(o)].concat()));
        j.extend(seg(0xE1, b"http://ns.adobe.com/xap/1.0/\0<gps/>"));
        j.extend(seg(0xE2, b"ICC_PROFILE\0\x01\x01icc"));
        j.extend(seg(0xE2, b"MPF\0index"));
        j.extend(seg(0xFE, b"comment"));
        j.extend(seg(0xDB, b"\0quant"));
        j.extend(seg(0xDA, b"\x01\x01\0\0?\0"));
        j.extend_from_slice(b"\x12\xFF\x00\x34\xFF\xD0\x56");
        j.extend_from_slice(&[0xFF, 0xD9]);
        j.extend_from_slice(b"\xFF\xD8trailing MPF image with GPS");
        j
    }

    #[test]
    fn jpeg_keeps_pixels_and_orientation_only() {
        let out = strip(sample_jpeg(6));
        let mut want = vec![0xFF, 0xD8];
        want.extend(seg(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"));
        want.extend(seg(0xE1, &[b"Exif\0\0".as_slice(), &tiff(6)].concat()));
        want.extend(seg(0xE2, b"ICC_PROFILE\0\x01\x01icc"));
        want.extend(seg(0xDB, b"\0quant"));
        want.extend(seg(0xDA, b"\x01\x01\0\0?\0"));
        want.extend_from_slice(b"\x12\xFF\x00\x34\xFF\xD0\x56\xFF\xD9");
        assert_eq!(out, want);
        assert_eq!(orientation(&tiff(6)), Some(6));
        // Upright photos need no EXIF at all.
        assert!(!strip(sample_jpeg(1)).windows(4).any(|w| w == b"Exif"));
    }

    #[test]
    fn webp_drops_exif_and_xmp() {
        let mut w = b"RIFF\0\0\0\0WEBP".to_vec();
        w.extend_from_slice(b"VP8X\x0a\0\0\0\x0c\0\0\0\0\0\0\0\0\0");
        w.extend_from_slice(b"VP8L\x03\0\0\0abc\0");
        let e = exif(3);
        w.extend_from_slice(b"EXIF");
        w.extend_from_slice(&(e.len() as u32).to_le_bytes());
        w.extend_from_slice(&e);
        if e.len() % 2 == 1 {
            w.push(0);
        }
        w.extend_from_slice(b"XMP \x04\0\0\0<x/>");
        let out = strip(w);
        let mut want = b"RIFF\0\0\0\0WEBP".to_vec();
        want.extend_from_slice(b"VP8X\x0a\0\0\0\x08\0\0\0\0\0\0\0\0\0");
        want.extend_from_slice(b"VP8L\x03\0\0\0abc\0");
        want.extend_from_slice(b"EXIF\x1a\0\0\0");
        want.extend_from_slice(&tiff(3));
        let n = (want.len() as u32 - 8).to_le_bytes();
        want[4..8].copy_from_slice(&n);
        assert_eq!(out, want);
    }

    #[test]
    fn png_drops_text_chunks() {
        let chunk =
            |ty: &[u8], d: &[u8]| [&(d.len() as u32).to_be_bytes()[..], ty, d, b"crc!"].concat();
        let ihdr = chunk(b"IHDR", b"0123456789abc");
        let idat = chunk(b"IDAT", b"pixels");
        let iend = chunk(b"IEND", b"");
        let p = [
            PNG,
            &ihdr,
            &chunk(b"tEXt", b"GPS\0here"),
            &chunk(b"eXIf", &exif(6)),
            &idat,
            &iend,
            b"junk",
        ]
        .concat();
        assert_eq!(strip(p), [PNG, &ihdr, &idat, &iend].concat());
    }

    #[test]
    fn broken_files_never_panic() {
        for f in [sample_jpeg(6), sample_gif(), sample_mp4(), sample_heic()] {
            for n in 0..f.len() {
                strip(f[..n].to_vec());
            }
        }
        let odd = b"not an image".to_vec();
        assert_eq!(strip(odd.clone()), odd);
    }

    const LOOP: &[u8] = b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0";
    const FRAME: &[u8] = b"\x21\xF9\x04\0\x0A\0\0\0\x2C\0\0\0\0\x01\0\x01\0\0\x02\x02\x4C\x01\0";

    fn sample_gif() -> Vec<u8> {
        [
            b"GIF89a\x01\0\x01\0\x80\0\0abcdef".as_slice(),
            LOOP,
            b"\x21\xFE\x05hello\0",
            b"\x21\xFF\x0BXMP DataXMP\x04<x/>\0",
            FRAME,
            b"\x3Bjunk",
        ]
        .concat()
    }

    #[test]
    fn gif_drops_comments_and_xmp() {
        let want = [
            b"GIF89a\x01\0\x01\0\x80\0\0abcdef".as_slice(),
            LOOP,
            FRAME,
            b"\x3B",
        ];
        assert_eq!(strip(sample_gif()), want.concat());
    }

    fn bx(ty: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], ty, body].concat()
    }

    fn sample_mp4() -> Vec<u8> {
        let trak = [bx(b"tkhd", b"track"), bx(b"meta", b"apple keys")].concat();
        let moov = [
            bx(b"mvhd", b"movie"),
            bx(b"udta", &bx(b"\xA9xyz", b"+51.5-000.1/")),
            bx(b"trak", &trak),
        ]
        .concat();
        [
            bx(b"ftyp", b"isom\0\0\0\0isommp42"),
            bx(b"moov", &moov),
            bx(b"uuid", b"xmp packet"),
            bx(b"mdat", b"frames"),
        ]
        .concat()
    }

    #[test]
    fn mp4_blanks_metadata_in_place() {
        let free = |n: usize| bx(b"free", &vec![0; n]);
        let trak = [bx(b"tkhd", b"track"), free(10)].concat();
        let moov = [bx(b"mvhd", b"movie"), free(20), bx(b"trak", &trak)].concat();
        let want = [
            bx(b"ftyp", b"isom\0\0\0\0isommp42"),
            bx(b"moov", &moov),
            free(10),
            bx(b"mdat", b"frames"),
        ]
        .concat();
        assert_eq!(strip(sample_mp4()), want);
    }

    fn sample_heic() -> Vec<u8> {
        let ftyp = bx(b"ftyp", b"heic\0\0\0\0mif1heic");
        let infe =
            |id: u8, ty: &[u8]| bx(b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], ty, b"\0"].concat());
        let iinf = [
            &[0, 0, 0, 0, 0, 3][..],
            &infe(1, b"hvc1"),
            &infe(2, b"Exif"),
            &infe(3, b"mime\0application/rdf+xml"),
        ]
        .concat();
        let meta = |mdat: u32| {
            let mut iloc = vec![1, 0, 0, 0, 0x44, 0, 0, 3];
            for (id, method, off, len) in [(1, 0, mdat, 6), (2, 1, 0, 8), (3, 0, mdat + 6, 7)] {
                iloc.extend([0, id, 0, method, 0, 0, 0, 1]);
                iloc.extend(off.to_be_bytes());
                iloc.extend((len as u32).to_be_bytes());
            }
            let body = [
                &[0, 0, 0, 0][..],
                &bx(b"hdlr", b"\0\0\0\0\0\0\0\0pict"),
                &bx(b"iinf", &iinf),
                &bx(b"iloc", &iloc),
                &bx(b"idat", b"EXIFDATA"),
            ]
            .concat();
            bx(b"meta", &body)
        };
        let at = (ftyp.len() + meta(0).len() + 8) as u32;
        [ftyp, meta(at), bx(b"mdat", b"PIXELSXMPDATA")].concat()
    }

    #[test]
    fn heic_zeroes_exif_and_xmp_items() {
        let h = sample_heic();
        let mut want = h.clone();
        for secret in [&b"EXIFDATA"[..], b"XMPDATA"] {
            let at = h.windows(secret.len()).position(|w| w == secret).unwrap();
            want[at..at + secret.len()].fill(0);
        }
        for ty in [&b"Exif"[..], b"mime"] {
            let at = h.windows(4).position(|w| w == ty).unwrap();
            want[at..at + 4].copy_from_slice(b"free");
        }
        let out = strip(h);
        assert_eq!(out, want);
        assert!(out.windows(6).any(|w| w == b"PIXELS"));
    }
}
