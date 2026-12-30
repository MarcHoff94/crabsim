//! The DXF drawings the window shows, read away from its drawing thread (ADR 0046, spec issue 416,
//! L3): each file on a thread of its own, once, with its lines and fills cut into parts the canvas
//! takes in a few a frame. A file that changes is read again while the canvas goes on showing it as
//! it was. Plain Rust with no egui or Bevy types.

use crabsim_chat::Waker;
use crabsim_dxf::{Bounds, Corner, Picture, Reading, Rgb};
use crabsim_model::layout::LengthUnit;
use crabsim_model::{Stamp, TreeFolder};
use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How many corners a part has at most, but for a fill that has more on its own: few enough that
/// giving one to the graphics card isn't felt.
pub const PART: usize = 65_536;

/// How often the files shown are looked at for changes.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// A layer of a drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerIn {
    pub name: String,
    pub colour: Rgb,
    /// The file has it switched off or frozen.
    pub off: bool,
}

/// What a drawing holds, for the panel.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Contents {
    /// The unit the file names, if crabsim knows it.
    pub unit: Option<LengthUnit>,
    /// The point its parts' corners are counted from, in its own coordinates.
    pub origin: [f64; 2],
    pub bounds: Option<Bounds>,
    pub layers: Vec<LayerIn>,
    /// What can't be drawn, by its kind, with how many.
    pub not_drawn: Vec<(String, usize)>,
    pub too_much: bool,
    pub broke_off: bool,
    pub far_off: bool,
    pub lines: usize,
}

/// Lines or filled triangles of one layer, ready for the graphics card.
pub struct Part {
    /// Its place in `Contents::layers`.
    pub layer: usize,
    /// The triangles of a fill, three places in `corners` each; none for lines, two corners each.
    pub triangles: Option<Vec<u32>>,
    pub corners: Vec<[f32; 3]>,
    /// Linear colours, one a corner.
    pub colours: Vec<[f32; 4]>,
}

/// A drawing read.
pub struct Ready {
    pub contents: Contents,
    /// Which reading it came of: another number is another picture.
    pub number: u64,
    /// The layers in the order they are drawn, the lowest first.
    pub order: Vec<usize>,
    parts: Mutex<Vec<Part>>,
    /// How long reading it took, and when it was asked for, less the time a question about it
    /// stood open.
    took: Duration,
    asked: Mutex<Instant>,
    shown: OnceLock<Duration>,
}

impl Ready {
    /// Its parts, for the canvas to take once.
    pub fn take_parts(&self) -> Vec<Part> {
        std::mem::take(&mut self.parts.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The user answered what the file left open, so waiting for it goes on from here.
    pub fn answered(&self) {
        *self.asked.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now() - self.took;
    }

    /// All of it is on the canvas now.
    pub fn is_shown(&self) {
        self.shown.get_or_init(|| self.asked.lock().unwrap_or_else(PoisonError::into_inner).elapsed());
    }

    /// How long it took from asking for it until all of it was on the canvas, once it is.
    pub fn shown_after(&self) -> Option<Duration> {
        self.shown.get().copied()
    }
}

/// Where a drawing is: in a project, whose files may lie in a crabsim file, or anywhere on this PC.
#[derive(Debug, Clone, PartialEq)]
pub struct At {
    pub folder: TreeFolder,
    /// Its path in `folder`.
    pub file: String,
}

impl At {
    /// The file at `path` on this PC.
    pub fn on_disk(path: &Path) -> At {
        At { folder: TreeFolder::from(path.parent().unwrap_or(Path::new(""))), file: path.file_name().unwrap_or_default().to_string_lossy().into_owned() }
    }

    /// Its whole path, which no other drawing has. One in a crabsim file can't be opened by it.
    pub fn place(&self) -> PathBuf {
        self.folder.place_of(&self.file)
    }

    fn stamp(&self) -> Option<Stamp> {
        self.folder.stamp(&self.file)
    }
}

type Inbox = Arc<Mutex<Option<Result<Ready, String>>>>;

struct UnderWay {
    inbox: Inbox,
    cancel: Arc<AtomicBool>,
    since: Instant,
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// A file as far as it is known.
#[derive(Default)]
struct Known {
    /// As it was when it was last read, or began to be.
    stamp: Option<Stamp>,
    /// How many metres one unit was taken to be.
    metres: Option<f64>,
    ready: Option<Arc<Ready>>,
    failed: Option<String>,
    under_way: Option<UnderWay>,
}

/// How a file stands.
pub enum Standing<'a> {
    /// Being read for the first time, since so long.
    Reading(Duration),
    Ready(&'a Arc<Ready>),
    Failed(&'a str),
}

/// The files read, by their paths.
#[derive(Default)]
pub struct DrawingFiles {
    files: HashMap<PathBuf, Known>,
    looked: Option<Instant>,
    readings: u64,
}

impl DrawingFiles {
    /// Has every file in `wanted` read, each with how many metres one of its units is as far as
    /// that is known, reads again those that changed, and lets go of all others.
    pub fn want(&mut self, wanted: &[(At, Option<f64>)], waker: Option<&Waker>) {
        let places: Vec<PathBuf> = wanted.iter().map(|(at, _)| at.place()).collect();
        self.files.retain(|path, _| places.contains(path));
        let look = self.looked.is_none_or(|looked| looked.elapsed() >= LOOK_AGAIN);
        if look {
            self.looked = Some(Instant::now());
        }
        for ((at, metres), path) in wanted.iter().zip(places) {
            let new = !self.files.contains_key(&path);
            let known = self.files.entry(path).or_default();
            // A larger unit needs finer curves in the file's own; a smaller one is served by them.
            let coarse = metres.is_some_and(|metres| known.metres.unwrap_or(0.001) * 2.0 < metres);
            if !new && !look && !coarse {
                continue;
            }
            let stamp = at.stamp();
            if new || coarse || stamp != known.stamp {
                self.readings += 1;
                known.stamp = stamp;
                known.metres = metres.or(known.metres);
                known.under_way = Some(start(at.clone(), known.metres, self.readings, waker.cloned()));
            }
        }
    }

    /// Takes in what was read since. Whether anything was.
    pub fn take_in(&mut self) -> bool {
        let mut came = false;
        for known in self.files.values_mut() {
            let answer = known.under_way.as_ref().and_then(|under_way| under_way.inbox.lock().unwrap_or_else(PoisonError::into_inner).take());
            let Some(answer) = answer else { continue };
            came = true;
            known.under_way = None;
            match answer {
                Ok(ready) => {
                    // What the file names is known now, and was read with.
                    known.metres = known.metres.or(ready.contents.unit.map(LengthUnit::metres));
                    known.ready = Some(Arc::new(ready));
                    known.failed = None;
                }
                Err(why) => {
                    known.ready = None;
                    known.failed = Some(why);
                }
            }
        }
        came
    }

    /// How the file stands, if it was wanted.
    pub fn standing(&self, path: &Path) -> Option<Standing<'_>> {
        let known = self.files.get(path)?;
        Some(match (&known.ready, &known.failed, &known.under_way) {
            (Some(ready), ..) => Standing::Ready(ready),
            (None, Some(why), None) => Standing::Failed(why),
            (None, _, Some(under_way)) => Standing::Reading(under_way.since.elapsed()),
            (None, None, None) => Standing::Reading(Duration::ZERO),
        })
    }

    pub fn ready(&self, path: &Path) -> Option<&Arc<Ready>> {
        self.files.get(path)?.ready.as_ref()
    }

    /// Whether a file is being read, also one that shows as it was meanwhile.
    pub fn reading(&self) -> bool {
        self.files.values().any(|known| known.under_way.is_some())
    }

    /// The file read at `from` was copied to `to`, so it needn't be read again there.
    pub fn copied(&mut self, from: &Path, to: &At) {
        let Some(mut known) = self.files.remove(from) else { return };
        let stamp = to.stamp();
        if known.ready.is_some() && known.stamp.map(|stamp| stamp.size) == stamp.map(|stamp| stamp.size) {
            known.stamp = stamp;
            self.files.insert(to.place(), known);
        }
    }
}

fn start(at: At, metres: Option<f64>, number: u64, waker: Option<Waker>) -> UnderWay {
    let (inbox, cancel): (Inbox, _) = (Arc::default(), Arc::new(AtomicBool::new(false)));
    let (to, stop) = (inbox.clone(), cancel.clone());
    let work = move || {
        let read = std::panic::catch_unwind(AssertUnwindSafe(|| read(&at, metres, number, &stop)));
        let read = read.unwrap_or_else(|_| Err("reading it broke off, by an error in crabsim".to_string()));
        if stop.load(Ordering::Relaxed) {
            return;
        }
        *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(read);
        if let Some(waker) = waker {
            waker();
        }
    };
    if let Err(error) = std::thread::Builder::new().name("reading a drawing".into()).spawn(work) {
        *inbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(Err(format!("it couldn't be read: {error}")));
    }
    UnderWay { inbox, cancel, since: Instant::now() }
}

fn read(at: &At, metres: Option<f64>, number: u64, cancel: &AtomicBool) -> Result<Ready, String> {
    let asked = Instant::now();
    let reading = Reading { metres, cancel: Some(cancel) };
    // One on the disk is read bit by bit, one in a crabsim file as a whole.
    let picture = match std::fs::File::open(at.place()) {
        Ok(file) => crabsim_dxf::read(std::io::BufReader::with_capacity(1 << 20, file), reading)?,
        Err(_) => {
            let bytes = at.folder.read(&at.file).map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => "there is no such file".to_string(),
                _ => format!("it can't be read: {error}"),
            })?;
            crabsim_dxf::read(std::io::Cursor::new(bytes), reading)?
        }
    };
    Ok(prepare(picture, number, asked))
}

/// The picture as the panel and the canvas take it.
fn prepare(picture: Picture, number: u64, asked: Instant) -> Ready {
    let lines = picture.lines();
    let mut contents = Contents {
        unit: picture.unit.and_then(LengthUnit::from_name),
        origin: picture.origin,
        bounds: picture.bounds,
        layers: Vec::with_capacity(picture.layers.len()),
        not_drawn: picture.not_drawn.into_iter().collect(),
        too_much: picture.too_much,
        broke_off: picture.broke_off,
        far_off: picture.far_off,
        lines,
    };
    // What there is most of first.
    contents.not_drawn.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let linear: Vec<f32> = (0..=255u8).map(linear).collect();
    let mut sizes = Vec::with_capacity(picture.layers.len());
    let mut parts = Vec::new();
    for (index, layer) in picture.layers.into_iter().enumerate() {
        sizes.push(size_of_a_triangle(&layer.fills, &layer.triangles));
        let mut part = |corners: &[Corner], triangles: Option<Vec<u32>>| {
            parts.push(Part {
                layer: index,
                triangles,
                corners: corners.iter().map(|corner| [corner.at[0], corner.at[1], 0.0]).collect(),
                colours: corners.iter().map(|Corner { colour: [r, g, b], .. }| [linear[*r as usize], linear[*g as usize], linear[*b as usize], 1.0]).collect(),
            });
        };
        for (triangles, (low, high)) in cut(&layer.triangles) {
            let counted = layer.triangles[triangles].iter().map(|corner| corner - low as u32).collect();
            part(&layer.fills[low..=high], Some(counted));
        }
        for corners in layer.lines.chunks(PART) {
            part(corners, None);
        }
        contents.layers.push(LayerIn { name: layer.name, colour: layer.colour, off: layer.off });
    }
    // The file's order says what covers what, but a layer is drawn as one: large areas lowest, so
    // that a hatch drawn late covers no text.
    let mut order: Vec<usize> = (0..contents.layers.len()).collect();
    order.sort_by(|a, b| sizes[*b].total_cmp(&sizes[*a]));
    Ready { contents, number, order, parts: Mutex::new(parts), took: asked.elapsed(), asked: Mutex::new(asked), shown: OnceLock::new() }
}

/// An sRGB value as a linear one.
fn linear(value: u8) -> f32 {
    let value = f32::from(value) / 255.0;
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

/// How large a layer's triangles are on average.
fn size_of_a_triangle(corners: &[Corner], triangles: &[u32]) -> f64 {
    let of = |corner: u32| corners[corner as usize].at.map(f64::from);
    let area = |triangle: &[u32; 3]| {
        let ([ax, ay], [bx, by], [cx, cy]) = (of(triangle[0]), of(triangle[1]), of(triangle[2]));
        ((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)).abs() / 2.0
    };
    let (triangles, _) = triangles.as_chunks::<3>();
    if triangles.is_empty() { 0.0 } else { triangles.iter().map(area).sum::<f64>() / triangles.len() as f64 }
}

/// Cuts triangles into parts between fills, each with its place in `triangles` and the lowest and
/// highest corner it uses.
fn cut(triangles: &[u32]) -> Vec<(std::ops::Range<usize>, (usize, usize))> {
    let mut parts = Vec::new();
    let mut part = (0..0, (usize::MAX, 0));
    for (place, triangle) in triangles.as_chunks::<3>().0.iter().enumerate() {
        let (low, high) = (*triangle.iter().min().expect("three") as usize, *triangle.iter().max().expect("three") as usize);
        let (range, (lowest, highest)) = &mut part;
        // The corners of a fill lie behind those of the fills before it.
        if range.end > range.start && low > *highest && high - *lowest >= PART {
            parts.push(std::mem::replace(&mut part, (place * 3..place * 3 + 3, (low, high))));
            continue;
        }
        range.end = place * 3 + 3;
        (*lowest, *highest) = ((*lowest).min(low), (*highest).max(high));
    }
    if !part.0.is_empty() {
        parts.push(part);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangles_are_cut_only_between_fills() {
        // Fills of four corners and two triangles each.
        let fills = 40_000u32;
        let triangles: Vec<u32> = (0..fills).flat_map(|fill| [0, 1, 2, 1, 2, 3].map(|corner| fill * 4 + corner)).collect();
        let parts = cut(&triangles);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.iter().map(|(range, _)| range.len()).sum::<usize>(), triangles.len());
        for (range, (low, high)) in parts {
            assert!(high - low < PART);
            assert!(triangles[range].iter().all(|corner| (low..=high).contains(&(*corner as usize))));
        }
        // One fill larger than a part stays whole.
        let large: Vec<u32> = (1..100_000u32).flat_map(|corner| [0, corner, corner + 1]).collect();
        assert_eq!(cut(&large), [(0..large.len(), (0, 100_000))]);
        assert!(cut(&[]).is_empty());
    }

    #[test]
    fn a_layer_of_large_areas_is_drawn_below_one_of_text() {
        let corner = |x: f32, y: f32| Corner { at: [x, y], colour: [255, 255, 255] };
        let layer = |name: &str, size: f32| crabsim_dxf::Layer {
            name: name.to_string(),
            colour: [255, 255, 255],
            fills: vec![corner(0.0, 0.0), corner(size, 0.0), corner(0.0, size)],
            triangles: vec![0, 1, 2],
            ..Default::default()
        };
        let ready = prepare(Picture { layers: vec![layer("Texts", 1.0), layer("Areas", 50.0)], ..Picture::default() }, 1, Instant::now());
        assert_eq!(ready.order, [1, 0]);
        assert_eq!(ready.take_parts().len(), 2);
        assert!(ready.take_parts().is_empty(), "taken once");
    }
}
