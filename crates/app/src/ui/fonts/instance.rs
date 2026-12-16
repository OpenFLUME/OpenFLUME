//! A static TrueType copy of one face of a font file, at chosen variation
//! coordinates, with `tnum` baked into the cmap and the GPOS kerning of
//! printable ASCII written as a legacy `kern` table.
//!
//! egui's font backend (`ab_glyph` over `ttf-parser`) draws a variable font
//! only at its default instance (SF Pro's is Display, wght 400, a size too
//! narrow for 13 px text, and SF Mono's is Light), does no shaping (so it
//! cannot select tabular figures) and reads kerning only from `kern`.  This
//! rebuilds what it needs, in memory, from the user's own font: every
//! cmap-mapped glyph is outlined through `ttf-parser` with the variations
//! applied and written back as a simple glyph (composites flattened, CFF
//! cubics approximated by quadratics), with its varied advance.  Nothing is
//! shipped; `fonts::system` caches the result in the user's cache dir.

use std::collections::BTreeMap;

use owned_ttf_parser::{self as ttf, GlyphId, Tag};

/// One rebuilt face and the metrics the style needs.
pub struct Instanced {
    pub bytes: Vec<u8>,
    /// `(ascender − descender + line gap) / units per em` as egui reads them.
    pub line_em: f32,
}

/// The digits the tabular test and the cmap rewrite look at.
const DIGITS: [char; 10] = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];

/// Rebuild face `index` of `data` at `coords` (axis tag, user value; axes
/// the font lacks are ignored).  `None` when the face cannot be parsed or
/// has no outlines egui could draw.
pub fn instance(data: &[u8], index: u32, coords: &[([u8; 4], f32)]) -> Option<Instanced> {
    let mut face = ttf::Face::parse(data, index).ok()?;
    for (tag, value) in coords {
        let _ = face.set_variation(Tag::from_bytes(tag), *value);
    }
    let upem = face.units_per_em();

    // Code points → glyphs, with the `tnum` forms swapped in.
    let tnum = single_substitutions(&face, b"tnum");
    let mut cmap: BTreeMap<u32, u16> = BTreeMap::new();
    for sub in face.tables().cmap?.subtables {
        if !sub.is_unicode() {
            continue;
        }
        sub.codepoints(|cp| {
            if let Some(g) = sub.glyph_index(cp) {
                let g = tnum.get(&g.0).copied().unwrap_or(g.0);
                cmap.entry(cp).or_insert(g);
            }
        });
    }
    if cmap.is_empty() {
        return None;
    }

    // Old glyph id → new id: .notdef first, then in code-point order.
    let mut remap: BTreeMap<u16, u16> = BTreeMap::new();
    let mut order: Vec<u16> = vec![0];
    remap.insert(0, 0);
    for &g in cmap.values() {
        remap.entry(g).or_insert_with(|| {
            order.push(g);
            (order.len() - 1) as u16
        });
    }

    let mut glyf = Vec::new();
    let mut loca: Vec<u32> = Vec::with_capacity(order.len() + 1);
    let mut hmtx = Vec::with_capacity(order.len() * 4);
    let mut bbox = Bbox::EMPTY;
    let (mut max_points, mut max_contours, mut max_advance) = (0usize, 0usize, 0u16);
    let (mut min_lsb, mut min_rsb, mut max_extent) = (i16::MAX, i16::MAX, i16::MIN);
    let mut pen = Pen::default();
    for &old in &order {
        loca.push(glyf.len() as u32);
        let gid = GlyphId(old);
        let advance = face.glyph_hor_advance(gid).unwrap_or(0);
        pen.clear();
        let _ = face.outline_glyph(gid, &mut pen);
        pen.finish();
        let b = pen.bbox();
        let lsb = if pen.contours.is_empty() { 0 } else { b.x0 };
        hmtx.extend_from_slice(&advance.to_be_bytes());
        hmtx.extend_from_slice(&lsb.to_be_bytes());
        max_advance = max_advance.max(advance);
        if !pen.contours.is_empty() {
            write_simple_glyph(&mut glyf, &pen.contours, b);
            bbox = bbox.union(b);
            max_points = max_points.max(pen.contours.iter().map(Vec::len).sum());
            max_contours = max_contours.max(pen.contours.len());
            min_lsb = min_lsb.min(lsb);
            min_rsb = min_rsb.min(clamp_i16(i32::from(advance) - i32::from(b.x1)));
            max_extent = max_extent.max(b.x1);
        }
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    }
    loca.push(glyf.len() as u32);
    if bbox == Bbox::EMPTY {
        return None;
    }

    let ascender = face.ascender();
    let descender = face.descender();
    let line_gap = face.line_gap();
    let line_em = f32::from(ascender - descender + line_gap) / f32::from(upem);

    let raw = face.raw_face();
    let n = order.len() as u16;

    let mut head = raw.table(Tag::from_bytes(b"head"))?.get(..54)?.to_vec();
    head[8..12].fill(0);
    put_i16(&mut head, 36, bbox.x0);
    put_i16(&mut head, 38, bbox.y0);
    put_i16(&mut head, 40, bbox.x1);
    put_i16(&mut head, 42, bbox.y1);
    put_i16(&mut head, 50, 1); // long loca

    let mut hhea = raw.table(Tag::from_bytes(b"hhea"))?.get(..36)?.to_vec();
    put_i16(&mut hhea, 4, ascender);
    put_i16(&mut hhea, 6, descender);
    put_i16(&mut hhea, 8, line_gap);
    put_u16(&mut hhea, 10, max_advance);
    put_i16(&mut hhea, 12, min_lsb.min(0));
    put_i16(&mut hhea, 14, min_rsb.min(0));
    put_i16(&mut hhea, 16, max_extent);
    put_u16(&mut hhea, 34, n);

    let mut maxp = vec![0u8; 32];
    put_u32(&mut maxp, 0, 0x0001_0000);
    put_u16(&mut maxp, 4, n);
    put_u16(&mut maxp, 6, max_points.min(usize::from(u16::MAX)) as u16);
    put_u16(&mut maxp, 8, max_contours.min(usize::from(u16::MAX)) as u16);
    put_u16(&mut maxp, 14, 2); // maxZones

    let mut post = vec![0u8; 32];
    put_u32(&mut post, 0, 0x0003_0000);
    if let Some(p) = raw
        .table(Tag::from_bytes(b"post"))
        .and_then(|p| p.get(4..16))
    {
        post[4..16].copy_from_slice(p);
    }

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"cmap", write_cmap(&cmap, &remap)),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (
            *b"loca",
            loca.iter().flat_map(|o| o.to_be_bytes()).collect(),
        ),
        (*b"maxp", maxp),
        (*b"post", post),
    ];
    if let Some(os2) = raw.table(Tag::from_bytes(b"OS/2")) {
        let mut os2 = os2.to_vec();
        // The varied line metrics are in `hhea` now: make readers use them.
        if os2.len() > 63 {
            os2[63] &= !0x80; // fsSelection USE_TYPO_METRICS (bit 7)
        }
        tables.push((*b"OS/2", os2));
    }
    let kern = ascii_kerning(&face, &cmap, &remap);
    if !kern.is_empty() {
        tables.push((*b"kern", write_kern(&kern)));
    }
    tables.sort_by_key(|(tag, _)| *tag);
    Some(Instanced {
        bytes: write_font(&tables),
        line_em,
    })
}

/// `(ascender − descender + line gap) / units per em` of a face as egui
/// lays it out, without rebuilding it.
pub fn line_em(data: &[u8], index: u32) -> Option<f32> {
    let face = ttf::Face::parse(data, index).ok()?;
    let h = face.ascender() - face.descender() + face.line_gap();
    Some(f32::from(h) / f32::from(face.units_per_em()))
}

/// Whether the digits of face `index` all advance the same width as egui
/// will draw them (no shaping, so the default forms).
pub fn digits_are_tabular(data: &[u8], index: u32) -> bool {
    let Ok(face) = ttf::Face::parse(data, index) else {
        return false;
    };
    let widths: Vec<Option<u16>> = DIGITS
        .iter()
        .map(|&c| face.glyph_index(c).and_then(|g| face.glyph_hor_advance(g)))
        .collect();
    widths[0].is_some() && widths.iter().all(|w| *w == widths[0])
}

/// The single substitutions of one GSUB feature (old glyph → new glyph).
fn single_substitutions(face: &ttf::Face<'_>, feature: &[u8; 4]) -> BTreeMap<u16, u16> {
    use ttf::gsub::{SingleSubstitution, SubstitutionSubtable};
    let mut out = BTreeMap::new();
    let Some(gsub) = face.tables().gsub else {
        return out;
    };
    let tag = Tag::from_bytes(feature);
    for f in gsub.features.into_iter().filter(|f| f.tag == tag) {
        for li in f.lookup_indices {
            let Some(lookup) = gsub.lookups.get(li) else {
                continue;
            };
            for sub in lookup.subtables.into_iter::<SubstitutionSubtable<'_>>() {
                let SubstitutionSubtable::Single(single) = sub else {
                    continue;
                };
                let coverage = single.coverage();
                for g in 0..face.number_of_glyphs() {
                    let Some(i) = coverage.get(GlyphId(g)) else {
                        continue;
                    };
                    let to = match single {
                        SingleSubstitution::Format1 { delta, .. } => {
                            Some((i32::from(g) + i32::from(delta)) as u16)
                        }
                        SingleSubstitution::Format2 { substitutes, .. } => {
                            substitutes.get(i).map(|s| s.0)
                        }
                    };
                    if let Some(to) = to {
                        out.entry(g).or_insert(to);
                    }
                }
            }
        }
    }
    out
}

/// GPOS `kern` x-advance adjustments between the glyphs of printable ASCII
/// (new glyph ids), the pairs that matter in UI text and that fit a legacy
/// `kern` subtable (≤ 95² pairs).
fn ascii_kerning(
    face: &ttf::Face<'_>,
    cmap: &BTreeMap<u32, u16>,
    remap: &BTreeMap<u16, u16>,
) -> BTreeMap<(u16, u16), i16> {
    use ttf::gpos::{PairAdjustment, PositioningSubtable};
    let mut out = BTreeMap::new();
    let glyphs: Vec<u16> = (0x20u32..0x7f)
        .filter_map(|c| cmap.get(&c).copied())
        .collect();
    let Some(gpos) = face.tables().gpos else {
        // A face with a legacy `kern` table already: carry its pairs over.
        for sub in face.tables().kern.into_iter().flat_map(|k| k.subtables) {
            let ttf::kern::Format::Format0(f0) = sub.format else {
                continue;
            };
            if !sub.horizontal || sub.variable {
                continue;
            }
            for p in f0.pairs {
                if let (Some(&a), Some(&b)) = (remap.get(&p.left().0), remap.get(&p.right().0)) {
                    out.entry((a, b)).or_insert(p.value);
                }
            }
        }
        return out;
    };
    let tag = Tag::from_bytes(b"kern");
    for f in gpos.features.into_iter().filter(|f| f.tag == tag) {
        for li in f.lookup_indices {
            let Some(lookup) = gpos.lookups.get(li) else {
                continue;
            };
            for sub in lookup.subtables.into_iter::<PositioningSubtable<'_>>() {
                let PositioningSubtable::Pair(pair) = sub else {
                    continue;
                };
                for &a in &glyphs {
                    let Some(ci) = pair.coverage().get(GlyphId(a)) else {
                        continue;
                    };
                    for &b in &glyphs {
                        let value = match pair {
                            PairAdjustment::Format1 { sets, .. } => sets
                                .get(ci)
                                .and_then(|set| set.get(GlyphId(b)))
                                .map(|(v, _)| v.x_advance),
                            PairAdjustment::Format2 {
                                classes, matrix, ..
                            } => matrix
                                .get((classes.0.get(GlyphId(a)), classes.1.get(GlyphId(b))))
                                .map(|(v, _)| v.x_advance),
                        };
                        if let Some(v) = value.filter(|v| *v != 0) {
                            out.entry((remap[&a], remap[&b])).or_insert(v);
                        }
                    }
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Bbox {
    x0: i16,
    y0: i16,
    x1: i16,
    y1: i16,
}

impl Bbox {
    const EMPTY: Bbox = Bbox {
        x0: i16::MAX,
        y0: i16::MAX,
        x1: i16::MIN,
        y1: i16::MIN,
    };

    fn union(self, o: Bbox) -> Bbox {
        Bbox {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }
}

fn clamp_i16(v: i32) -> i16 {
    v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

fn round(v: f32) -> i16 {
    clamp_i16(if v >= 0.0 { v + 0.5 } else { v - 0.5 } as i32)
}

/// A point of a TrueType contour.
#[derive(Clone, Copy, PartialEq)]
struct Pt {
    x: i16,
    y: i16,
    on: bool,
}

/// Collects an outline as TrueType contours (on- and off-curve points).
#[derive(Default)]
struct Pen {
    contours: Vec<Vec<Pt>>,
    current: Vec<Pt>,
    last: (f32, f32),
}

impl Pen {
    fn clear(&mut self) {
        self.contours.clear();
        self.current.clear();
    }

    fn push(&mut self, x: f32, y: f32, on: bool) {
        self.current.push(Pt {
            x: round(x),
            y: round(y),
            on,
        });
    }

    fn end_contour(&mut self) {
        let mut c = std::mem::take(&mut self.current);
        // A closing point that repeats the start is implicit in TrueType.
        if c.len() > 1 && c.first() == c.last() {
            c.pop();
        }
        if c.len() > 1 {
            self.contours.push(c);
        }
    }

    fn finish(&mut self) {
        if !self.current.is_empty() {
            self.end_contour();
        }
    }

    fn bbox(&self) -> Bbox {
        self.contours.iter().flatten().fold(Bbox::EMPTY, |b, p| {
            b.union(Bbox {
                x0: p.x,
                y0: p.y,
                x1: p.x,
                y1: p.y,
            })
        })
    }
}

impl ttf::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        if !self.current.is_empty() {
            self.end_contour();
        }
        self.push(x, y, true);
        self.last = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.push(x, y, true);
        self.last = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.push(x1, y1, false);
        self.push(x, y, true);
        self.last = (x, y);
    }

    /// CFF outlines: each cubic becomes `n` quadratics, the control point of
    /// each the classic midpoint approximation of its cubic piece.
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x0, y0) = self.last;
        let len = (x1 - x0).abs() + (y1 - y0).abs() + (x2 - x1).abs() + (y2 - y1).abs();
        let n = ((len / 128.0) as usize).clamp(1, 8);
        let at = |t: f32| {
            let u = 1.0 - t;
            let p = |a: f32, b: f32, c: f32, d: f32| {
                u * u * u * a + 3.0 * u * u * t * b + 3.0 * u * t * t * c + t * t * t * d
            };
            let dp = |a: f32, b: f32, c: f32, d: f32| {
                3.0 * u * u * (b - a) + 6.0 * u * t * (c - b) + 3.0 * t * t * (d - c)
            };
            (
                (p(x0, x1, x2, x), p(y0, y1, y2, y)),
                (dp(x0, x1, x2, x), dp(y0, y1, y2, y)),
            )
        };
        for i in 0..n {
            let (t0, t1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let ((ax, ay), (dax, day)) = at(t0);
            let ((bx, by), (dbx, dby)) = at(t1);
            let h = (t1 - t0) / 3.0;
            // The piece's own cubic control points, then the quadratic.
            let (c1x, c1y) = (ax + dax * h, ay + day * h);
            let (c2x, c2y) = (bx - dbx * h, by - dby * h);
            let qx = (3.0 * (c1x + c2x) - ax - bx) / 4.0;
            let qy = (3.0 * (c1y + c2y) - ay - by) / 4.0;
            self.push(qx, qy, false);
            self.push(bx, by, true);
        }
        self.last = (x, y);
    }

    fn close(&mut self) {
        self.end_contour();
    }
}

fn write_simple_glyph(out: &mut Vec<u8>, contours: &[Vec<Pt>], b: Bbox) {
    out.extend_from_slice(&(contours.len() as i16).to_be_bytes());
    for v in [b.x0, b.y0, b.x1, b.y1] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut end = 0usize;
    for c in contours {
        end += c.len();
        out.extend_from_slice(&((end - 1) as u16).to_be_bytes());
    }
    out.extend_from_slice(&0u16.to_be_bytes()); // no instructions
    let points: Vec<Pt> = contours.iter().flatten().copied().collect();
    // Flags with short vectors where a delta fits a byte.
    const ON: u8 = 0x01;
    const X_SHORT: u8 = 0x02;
    const Y_SHORT: u8 = 0x04;
    const X_SAME_OR_POS: u8 = 0x10;
    const Y_SAME_OR_POS: u8 = 0x20;
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    let (mut px, mut py) = (0i32, 0i32);
    for p in &points {
        let mut flag = if p.on { ON } else { 0 };
        let (dx, dy) = (i32::from(p.x) - px, i32::from(p.y) - py);
        (px, py) = (i32::from(p.x), i32::from(p.y));
        if dx == 0 {
            flag |= X_SAME_OR_POS;
        } else if dx.abs() < 256 {
            flag |= X_SHORT | if dx > 0 { X_SAME_OR_POS } else { 0 };
            xs.push(dx.unsigned_abs() as u8);
        } else {
            xs.extend_from_slice(&clamp_i16(dx).to_be_bytes());
        }
        if dy == 0 {
            flag |= Y_SAME_OR_POS;
        } else if dy.abs() < 256 {
            flag |= Y_SHORT | if dy > 0 { Y_SAME_OR_POS } else { 0 };
            ys.push(dy.unsigned_abs() as u8);
        } else {
            ys.extend_from_slice(&clamp_i16(dy).to_be_bytes());
        }
        out.push(flag);
    }
    out.extend_from_slice(&xs);
    out.extend_from_slice(&ys);
}

/// A format 12 cmap (Windows Unicode full repertoire) of sequential groups.
fn write_cmap(cmap: &BTreeMap<u32, u16>, remap: &BTreeMap<u16, u16>) -> Vec<u8> {
    let mut groups: Vec<(u32, u32, u32)> = Vec::new();
    for (&cp, g) in cmap {
        let gid = u32::from(remap[g]);
        match groups.last_mut() {
            Some((start, end, first)) if *end + 1 == cp && *first + (cp - *start) == gid => {
                *end = cp;
            }
            _ => groups.push((cp, cp, gid)),
        }
    }
    let mut out = Vec::with_capacity(12 + 16 + groups.len() * 12);
    put_be(&mut out, &[0u16.to_be_bytes(), 1u16.to_be_bytes()]);
    put_be(&mut out, &[3u16.to_be_bytes(), 10u16.to_be_bytes()]);
    out.extend_from_slice(&12u32.to_be_bytes());
    out.extend_from_slice(&12u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&(16 + groups.len() as u32 * 12).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&(groups.len() as u32).to_be_bytes());
    for (s, e, g) in groups {
        for v in [s, e, g] {
            out.extend_from_slice(&v.to_be_bytes());
        }
    }
    out
}

/// A version 0 `kern` table with one horizontal format 0 subtable.
fn write_kern(pairs: &BTreeMap<(u16, u16), i16>) -> Vec<u8> {
    let n = pairs.len().min(10_000) as u16;
    let (mut search, mut selector) = (1u16, 0u16);
    while search * 2 <= n {
        search *= 2;
        selector += 1;
    }
    let mut out = Vec::new();
    put_be(&mut out, &[0u16.to_be_bytes(), 1u16.to_be_bytes()]);
    put_be(
        &mut out,
        &[
            0u16.to_be_bytes(),
            (14 + 6 * n).to_be_bytes(),
            1u16.to_be_bytes(), // horizontal, format 0
            n.to_be_bytes(),
            (search * 6).to_be_bytes(),
            selector.to_be_bytes(),
            ((n - search) * 6).to_be_bytes(),
        ],
    );
    for ((a, b), v) in pairs.iter().take(usize::from(n)) {
        put_be(
            &mut out,
            &[a.to_be_bytes(), b.to_be_bytes(), v.to_be_bytes()],
        );
    }
    out
}

fn put_be(out: &mut Vec<u8>, words: &[[u8; 2]]) {
    for w in words {
        out.extend_from_slice(w);
    }
}

fn put_u16(buf: &mut [u8], at: usize, v: u16) {
    buf[at..at + 2].copy_from_slice(&v.to_be_bytes());
}

fn put_i16(buf: &mut [u8], at: usize, v: i16) {
    buf[at..at + 2].copy_from_slice(&v.to_be_bytes());
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    buf[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(w))
    })
}

/// The sfnt container: table directory, 4-byte aligned tables, checksums
/// and `head.checkSumAdjustment`.
fn write_font(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let n = tables.len() as u16;
    let (mut search, mut selector) = (1u16, 0u16);
    while search * 2 <= n {
        search *= 2;
        selector += 1;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    put_be(
        &mut out,
        &[
            n.to_be_bytes(),
            (search * 16).to_be_bytes(),
            selector.to_be_bytes(),
            ((n - search) * 16).to_be_bytes(),
        ],
    );
    let mut offset = 12 + 16 * tables.len();
    let mut head_at = None;
    for (tag, data) in tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_at = Some(offset);
        }
        offset += data.len().div_ceil(4) * 4;
    }
    for (_, data) in tables {
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    if let Some(at) = head_at {
        let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[at + 8..at + 12].copy_from_slice(&adjust.to_be_bytes());
    }
    out
}
