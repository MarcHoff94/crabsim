//! What crabsim makes of a DXF, without the window: how long reading it took and what it holds,
//! and with a second argument a picture of it as SVG.
//!
//! `cargo run --release -p crabsim-dxf --example look -- hall.dxf hall.svg`
//!
//! With `--contents` it also keeps what the layers hold, as looking for a hall does.

use crabsim_dxf::{read, read_contents, Contents, Corner, Reading};
use std::fmt::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let contents = std::env::args().any(|arg| arg == "--contents");
    let mut args = std::env::args().skip(1).filter(|arg| arg != "--contents");
    let file = args.next().ok_or("give a DXF file, and one to write its picture to")?;
    let started = std::time::Instant::now();
    let from = std::io::BufReader::with_capacity(1 << 16, std::fs::File::open(&file)?);
    let Contents { picture, parts, .. } = match contents {
        true => read_contents(from, Reading::default())?,
        false => Contents { picture: read(from, Reading::default())?, ..Contents::default() },
    };
    println!("{file}: read in {:.0} ms, unit {:?}, {} lines, {} triangles, origin {:?}", started.elapsed().as_secs_f64() * 1000.0, picture.unit, picture.lines(), picture.triangles(), picture.origin);
    println!("  bounds {:?}, far off {}, too much {}, broke off {}, not drawn {:?}", picture.bounds, picture.far_off, picture.too_much, picture.broke_off, picture.not_drawn);
    if contents {
        println!("  {} parts", parts.len());
    }
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        println!("  {}", status.lines().find(|line| line.starts_with("VmHWM")).unwrap_or_default());
    }
    for layer in &picture.layers {
        println!("  {:?} {:?}{}: {} lines, {} triangles", layer.name, layer.colour, if layer.off { " off" } else { "" }, layer.lines.len() / 2, layer.triangles.len() / 3);
    }
    let (Some(to), Some(bounds)) = (args.next(), picture.bounds) else { return Ok(()) };
    let [width, height] = bounds.size();
    let mut svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1600\" viewBox=\"{} {} {width} {height}\"><rect x=\"{0}\" y=\"{1}\" width=\"{width}\" height=\"{height}\" fill=\"#14181f\"/>", -width / 2.0, -height / 2.0);
    let point = |corner: &Corner| format!("{},{}", corner.at[0], -corner.at[1]);
    for layer in picture.layers.iter().filter(|layer| !layer.off) {
        for triangle in layer.triangles.chunks(3) {
            let corners: Vec<String> = triangle.iter().map(|&at| point(&layer.fills[at as usize])).collect();
            let [r, g, b] = layer.fills[triangle[0] as usize].colour;
            write!(svg, "<polygon points=\"{}\" fill=\"rgb({r},{g},{b})\"/>", corners.join(" "))?;
        }
        for line in layer.lines.chunks(2) {
            let [r, g, b] = line[0].colour;
            write!(svg, "<path d=\"M{} L{}\" stroke=\"rgb({r},{g},{b})\" stroke-width=\"{}\"/>", point(&line[0]), point(&line[1]), width / 1600.0)?;
        }
    }
    std::fs::write(to, svg + "</svg>")?;
    Ok(())
}
