//! What drawing a page would unpack. The renderer decodes images, fonts and drawings in
//! full, whatever they unpack to, so each is weighed first, as the renderer itself reads
//! the file. A few kilobytes can otherwise ask for gigabytes and end the app.
use flate2::read::DeflateDecoder;
use hayro::hayro_syntax::{
    Filter,
    content::{
        TypedIter,
        ops::{InlineImage, TypedInstruction, XObject},
    },
    object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream},
    page::Page,
    xref::XRef,
};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};

/// An A4 or Letter page at 600 dpi has 35 million pixels.
const MAX_PIXELS: u64 = 40_000_000;
const MAX_SIDE: u64 = 16_384;
/// Such a page in colour, before the renderer converts it.
const MAX_UNPACKED: usize = 128 * 1024 * 1024;
/// The renderer keeps every image until the page is drawn. Scanners often store one page
/// as several layers, so a page may draw two of the largest.
const PAGE: Weight = Weight {
    pixels: 2 * MAX_PIXELS,
    bytes: 2 * MAX_UNPACKED,
};
/// Far more than a real page refers to.
const MAX_OBJECTS: usize = 50_000;
const MAX_DEPTH: u32 = 50;

/// What images, fonts and drawings unpack to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Weight {
    pixels: u64,
    bytes: usize,
}

impl Weight {
    /// `None` once a page would hold too much.
    fn plus(self, other: Self) -> Option<Self> {
        let pixels = self.pixels.checked_add(other.pixels)?;
        let bytes = self.bytes.checked_add(other.bytes)?;
        (pixels <= PAGE.pixels && bytes <= PAGE.bytes).then_some(Self { pixels, bytes })
    }
}

/// Pages share fonts, images and drawings, so each is weighed once. `None` is over a
/// limit by itself.
#[derive(Default)]
pub(crate) struct Weights {
    streams: HashMap<ObjectIdentifier, Option<Weight>>,
    drawn: HashMap<ObjectIdentifier, Option<Weight>>,
}

impl Weights {
    /// Whether everything `page` draws stays within the limits.
    pub(crate) fn allow(&mut self, page: &Page<'_>) -> bool {
        self.page(page).is_some()
    }

    fn page(&mut self, page: &Page<'_>) -> Option<Weight> {
        let (xref, dict) = (page.xref(), page.raw());
        let own = ["Contents", "Annots"].map(|key| dict.get_raw::<Object<'_>>(key));
        let own = self.reachable(xref, own.into_iter().flatten().collect())?;
        // A page without resources has those of the level above it.
        let mut level = Some(dict.clone());
        let mut resources = None;
        for _ in 0..MAX_DEPTH {
            let Some(dict) = level.filter(|_| resources.is_none()) else {
                break;
            };
            resources = dict.get::<Dict<'_>>("Resources");
            level = dict.get::<Dict<'_>>("Parent");
        }
        let resources = resources.unwrap_or_else(Dict::empty);
        own.plus(self.content(xref, page.typed_operations(), &resources, 0)?)
    }

    /// Images and forms count each time they are drawn, and only then: many files list
    /// the images of all pages with every page.
    fn content(
        &mut self,
        xref: &XRef,
        mut operations: TypedIter<'_>,
        resources: &Dict<'_>,
        depth: u32,
    ) -> Option<Weight> {
        let other = resources
            .entries()
            .filter(|(key, _)| key.as_ref() != b"XObject")
            .map(|(_, value)| value)
            .collect();
        let mut total = self.reachable(xref, other)?;
        let objects = resources.get::<Dict<'_>>("XObject");
        while let Some(operation) = operations.next() {
            let weight = match operation {
                TypedInstruction::InlineImage(InlineImage(image)) => weigh(image, true)?,
                TypedInstruction::XObject(XObject(name)) => {
                    let Some(stream) = objects.as_ref().and_then(|o| o.get::<Stream<'_>>(name))
                    else {
                        continue;
                    };
                    let id = objects.as_ref().and_then(|o| o.get_ref(name));
                    let id = id.map(ObjectIdentifier::from);
                    match id.and_then(|id| self.drawn.get(&id)) {
                        Some(known) => (*known)?,
                        None => {
                            // A form that draws itself is drawn once.
                            if let Some(id) = id {
                                self.drawn.insert(id, Some(Weight::default()));
                            }
                            let weight = self.object(xref, &stream, resources, depth);
                            if let Some(id) = id {
                                self.drawn.insert(id, weight);
                            }
                            weight?
                        }
                    }
                }
                _ => continue,
            };
            total = total.plus(weight)?;
        }
        Some(total)
    }

    fn object(
        &mut self,
        xref: &XRef,
        stream: &Stream<'_>,
        resources: &Dict<'_>,
        depth: u32,
    ) -> Option<Weight> {
        let dict = stream.dict();
        let own = weigh(stream, is_image(dict))?;
        if is_image(dict) {
            // Its mask and colours.
            let rest = dict.entries().map(|(_, value)| value).collect();
            return own.plus(self.reachable(xref, rest)?);
        }
        if depth == MAX_DEPTH {
            return None;
        }
        let Ok(content) = stream.decoded_data() else {
            return Some(own);
        };
        let inner = dict.get::<Dict<'_>>("Resources");
        let resources = inner.as_ref().unwrap_or(resources);
        own.plus(self.content(xref, TypedIter::new(&content), resources, depth + 1)?)
    }

    /// Everything `open` leads to, each once.
    fn reachable<'a>(
        &mut self,
        xref: &'a XRef,
        mut open: Vec<MaybeRef<Object<'a>>>,
    ) -> Option<Weight> {
        let mut seen = HashSet::new();
        let mut total = Weight::default();
        let mut count = 0;
        while let Some(next) = open.pop() {
            count += 1;
            if count > MAX_OBJECTS {
                return None;
            }
            let (id, object) = match next {
                MaybeRef::NotRef(object) => (None, object),
                MaybeRef::Ref(reference) => {
                    let id = ObjectIdentifier::from(reference);
                    if !seen.insert(id) {
                        continue;
                    }
                    let Some(object) = xref.get::<Object<'_>>(id) else {
                        continue;
                    };
                    (Some(id), object)
                }
            };
            match object {
                Object::Dict(dict) if !is_page(&dict) => push(&dict, &mut open),
                Object::Array(array) => open.extend(array.raw_iter()),
                Object::Stream(stream) => {
                    let image = is_image(stream.dict());
                    let weight = match id {
                        Some(id) => *self
                            .streams
                            .entry(id)
                            .or_insert_with(|| weigh(&stream, image)),
                        None => weigh(&stream, image),
                    };
                    total = total.plus(weight?)?;
                    push(stream.dict(), &mut open);
                }
                _ => {}
            }
        }
        Some(total)
    }
}

fn is_image(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>("Subtype")
        .is_some_and(|name| name.as_ref() == b"Image")
}

/// Links lead to other pages, and from there through the whole file.
fn is_page(dict: &Dict<'_>) -> bool {
    dict.get::<Name<'_>>("Type")
        .is_some_and(|name| matches!(name.as_ref(), b"Page" | b"Pages" | b"Catalog"))
}

fn push<'a>(dict: &Dict<'a>, open: &mut Vec<MaybeRef<Object<'a>>>) {
    open.extend(
        dict.entries()
            .filter(|(key, _)| !matches!(key.as_ref(), b"Parent" | b"P"))
            .map(|(_, value)| value),
    );
}

fn weigh(stream: &Stream<'_>, image: bool) -> Option<Weight> {
    let dict = stream.dict();
    let side = |short: &str, long: &str| {
        let side = dict.get::<u32>(short).or_else(|| dict.get::<u32>(long));
        u64::from(side.unwrap_or(0))
    };
    let (w, h) = (side("W", "Width"), side("H", "Height"));
    let pixels = if image { area(w, h)? } else { 0 };
    let mut data = stream.raw_data().into_owned();
    let filters = stream.filters();
    let mut bytes = data.len();
    for (index, filter) in filters.iter().enumerate() {
        let more = index + 1 < filters.len();
        let own = |pixels| Some(Weight { pixels, bytes });
        (data, bytes) = match filter {
            Filter::Crypt => (data, bytes),
            Filter::FlateDecode => inflate(&data, more)?,
            Filter::LzwDecode => other(data, "LZWDecode", stream)?,
            Filter::RunLengthDecode => other(data, "RunLengthDecode", stream)?,
            Filter::Ascii85Decode => other(data, "ASCII85Decode", stream)?,
            Filter::AsciiHexDecode => other(data, "ASCIIHexDecode", stream)?,
            // The image formats end the chain. This one is cut to the size stated above;
            // the others go by a size of their own.
            Filter::DctDecode => return own(pixels),
            Filter::JpxDecode => return own(jpx_area(&data)?.max(pixels)),
            Filter::Jbig2Decode => return own(jbig2_area(&data, h)?.max(pixels)),
            Filter::CcittFaxDecode => {
                let columns = params(stream).iter().find_map(|p| p.get::<u32>("Columns"));
                return own(area(columns.unwrap_or(1728).into(), h.max(1))?.max(pixels));
            }
        };
    }
    Some(Weight { pixels, bytes })
}

fn area(w: u64, h: u64) -> Option<u64> {
    ((1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h) && w * h <= MAX_PIXELS)
        .then_some(w * h)
}

fn params<'a>(stream: &Stream<'a>) -> Vec<Dict<'a>> {
    ["DP", "DecodeParms"]
        .iter()
        .flat_map(|key| {
            stream.dict().get::<Dict<'a>>(key).into_iter().chain(
                stream
                    .dict()
                    .get::<Array<'a>>(key)
                    .into_iter()
                    .flat_map(|array| array.filter_iter::<Dict<'a>>().collect::<Vec<_>>()),
            )
        })
        .collect()
}

/// The unpacked data, kept only if another filter follows, and its size.
fn inflate(data: &[u8], keep: bool) -> Option<(Vec<u8>, usize)> {
    // As the renderer does: with or without a zlib header, up to the first error.
    let body = match data {
        [cmf, flg, body @ ..]
            if cmf & 0x0f == 8
                && (u16::from(*cmf) << 8 | u16::from(*flg)).is_multiple_of(31)
                && flg & 0x20 == 0 =>
        {
            body
        }
        _ => data,
    };
    let mut unpacked = Vec::new();
    let mut total = 0;
    let mut decoder = DeflateDecoder::new(body);
    let mut buffer = vec![0; 64 * 1024];
    while let Ok(read @ 1..) = decoder.read(&mut buffer) {
        total += read;
        if total > MAX_UNPACKED {
            return None;
        }
        if keep {
            unpacked.extend_from_slice(&buffer[..read]);
        }
    }
    Some((unpacked, total))
}

fn other(data: Vec<u8>, name: &str, stream: &Stream<'_>) -> Option<(Vec<u8>, usize)> {
    let mut dict = lopdf::dictionary! { "Filter" => name };
    if let Some(early) = params(stream)
        .iter()
        .find_map(|p| p.get::<i32>("EarlyChange"))
    {
        dict.set(
            "DecodeParms",
            lopdf::dictionary! { "EarlyChange" => i64::from(early) },
        );
    }
    match lopdf::Stream::new(dict, data).decompressed_content_with_limit(MAX_UNPACKED) {
        Ok(unpacked) => {
            let size = unpacked.len();
            Some((unpacked, size))
        }
        // Over the limit, or damaged.
        Err(_) => None,
    }
}

fn number(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes).into())
}

/// JPEG 2000: the size follows the start of the image data.
fn jpx_area(data: &[u8]) -> Option<u64> {
    const START: [u8; 4] = [0xff, 0x4f, 0xff, 0x51];
    let mut largest = None;
    for at in (0..data.len()).filter(|at| data[*at..].starts_with(&START)) {
        let area = area(number(data, at + 8)?, number(data, at + 12)?)?;
        largest = largest.max(Some(area));
    }
    largest
}

/// JBIG2: a list of segments, one of which states the page's size.
fn jbig2_area(data: &[u8], height: u64) -> Option<u64> {
    const PAGE_INFORMATION: u8 = 48;
    let mut largest = None;
    let mut at = 0_usize;
    while let Some(segment) = number(data, at) {
        let Some(flags) = data.get(at + 4) else { break };
        let Some(count) = data.get(at + 5) else { break };
        // Which other segments it refers to: how many, one bit each, then their numbers.
        let (count, mut next) = match count >> 5 {
            7 => {
                let count = (number(data, at + 5)? & 0x1fff_ffff) as usize;
                (count, at + 9 + (count + 1).div_ceil(8))
            }
            count => (count.into(), at + 6),
        };
        let size = match segment {
            0..=256 => 1,
            257..=65_536 => 2,
            _ => 4,
        };
        next += count * size + if flags & 0x40 == 0 { 1 } else { 4 };
        let Some(length) = number(data, next) else {
            break;
        };
        next += 4;
        if flags & 0x3f == PAGE_INFORMATION {
            let rows = match number(data, next + 4)? {
                // Not known when the page was started.
                0xffff_ffff => height,
                rows => rows,
            };
            largest = largest.max(Some(area(number(data, next)?, rows)?));
        }
        if length == 0xffff_ffff {
            break;
        }
        at = next.checked_add(length as usize)?;
    }
    largest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_with_a_size_of_their_own_are_read_by_it() {
        let jpx = |w: u32, h: u32| {
            let mut data = b"box\xff\x4f\xff\x51\0\x29\0\0".to_vec();
            data.extend(w.to_be_bytes());
            data.extend(h.to_be_bytes());
            data
        };
        assert_eq!(jpx_area(&jpx(4960, 7016)), Some(4960 * 7016));
        assert_eq!(jpx_area(&jpx(60_000, 60_000)), None);
        assert_eq!(jpx_area(&[jpx(10, 10), jpx(60_000, 2)].concat()), None);
        assert_eq!(jpx_area(&jpx(10, 10)[..12]), None);
        assert_eq!(jpx_area(b"nothing"), None);

        // A symbol dictionary, then the page that refers to it.
        let jbig2 = |w: u32, h: u32| {
            let mut data = vec![0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 3, 9, 9, 9];
            data.extend([0, 0, 0, 1, 48, 0x20, 0, 1, 0, 0, 0, 19]);
            data.extend(w.to_be_bytes());
            data.extend(h.to_be_bytes());
            data.extend([0; 11]);
            data.extend([0, 0, 0, 2, 49, 0, 1, 0, 0, 0, 0]);
            data
        };
        assert_eq!(jbig2_area(&jbig2(4960, 7016), 1), Some(4960 * 7016));
        assert_eq!(jbig2_area(&jbig2(100, u32::MAX), 50), Some(5000));
        assert_eq!(jbig2_area(&jbig2(60_000, 60_000), 1), None);
        assert_eq!(jbig2_area(&jbig2(10, 10)[..14], 1), None);
        assert_eq!(jbig2_area(b"", 1), None);
    }
}
