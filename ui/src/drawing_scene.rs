//! Drawing a layout's DXF drawings under the model (ADR 0046, spec issue 416, L3): each file's
//! lines and fills as meshes, given to the graphics card a few a frame, and each drawing as
//! entities that show them. Moving, turning, fading and switching layers only change those
//! entities, never a mesh. What shows is worked out in `crabsim_window::layouts`.

use crate::{Ui, WorldCamera};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use crabsim_window::drawing_files::{Part, PART};
use crabsim_window::layouts::OnCanvas;
use std::collections::HashMap;
use std::path::PathBuf;

/// The drawings' layer of the scene: with a layout shown alone the camera sees this one only, not
/// the model's.
const DRAWINGS: usize = 1;

/// How far below the objects, at 0, the lowest drawing lies, and how far apart drawings are: all of
/// them lie under every object, connection and MU.
const LOWEST: f32 = -20.0;
const APART: f32 = 0.05;

/// How far apart the layers of a drawing are, thinned out when it has very many, and how far its
/// lines are above its fills.
const LAYERS_APART: f32 = 1e-4;
const LINES_ABOVE: f32 = 0.02;

/// How many corners are given to the graphics card in one frame, 28 bytes each: three full parts,
/// or the many small ones of a drawing with many layers.
const CORNERS_A_FRAME: usize = 3 * PART;

/// A drawing's file in the scene.
struct InScene {
    /// Which reading of the file it is.
    number: u64,
    /// The parts still to be given to the graphics card.
    waiting: Vec<Part>,
    /// Its meshes: the layer of each, whether it is lines, and the mesh.
    meshes: Vec<(usize, bool, Handle<Mesh>)>,
}

/// A drawing of a layout in the scene.
struct Placed {
    root: Entity,
    number: u64,
    material: Handle<StandardMaterial>,
    /// An entity for each mesh of its file so far, with its layer.
    entities: Vec<(usize, Entity)>,
}

/// What of the drawings is in the scene.
#[derive(Resource, Default)]
pub struct DrawingScene {
    files: HashMap<PathBuf, InScene>,
    placed: HashMap<(String, PathBuf), Placed>,
    /// `Layouts::revision` as it was when the scene was last brought up to it.
    revision: Option<u64>,
}

fn mesh(part: Part) -> Mesh {
    let topology = if part.triangles.is_some() { PrimitiveTopology::TriangleList } else { PrimitiveTopology::LineList };
    // Only the graphics card needs it: the window's memory is free again once it has it.
    let mesh = Mesh::new(topology, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, part.corners)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, part.colours);
    match part.triangles {
        Some(triangles) => mesh.with_inserted_indices(Indices::U32(triangles)),
        None => mesh,
    }
}

/// How high a layer's lines or fills lie in their drawing.
fn height(order: &[usize], layer: usize, lines: bool) -> f32 {
    let place = order.iter().position(|&at| at == layer).unwrap_or(0) as f32;
    let apart = LAYERS_APART.min(LINES_ABOVE / (order.len() + 1) as f32);
    place * apart + if lines { LINES_ABOVE } else { 0.0 }
}

/// Brings the scene up to what the Layout panel shows, a few parts of new drawings a frame.
pub fn draw_drawings(
    mut commands: Commands,
    ui: Res<Ui>,
    mut scene: ResMut<DrawingScene>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    camera: Single<(Entity, Option<&RenderLayers>), With<WorldCamera>>,
) {
    let scene = &mut *scene;
    let coming = scene.files.values().any(|file| !file.waiting.is_empty());
    if scene.revision == Some(ui.layouts.revision()) && !coming {
        return;
    }
    scene.revision = Some(ui.layouts.revision());

    let seen = if ui.layouts.alone().is_some() { RenderLayers::layer(DRAWINGS) } else { RenderLayers::from_layers(&[0, DRAWINGS]) };
    let (camera, sees) = *camera;
    if sees != Some(&seen) {
        commands.entity(camera).insert(seen);
    }

    let shown = ui.layouts.on_canvas();
    // A file read again takes the place of what it was once all of it is there.
    let mut files: HashMap<PathBuf, InScene> = HashMap::new();
    let mut budget = CORNERS_A_FRAME;
    for OnCanvas { file, ready, .. } in &shown {
        if files.contains_key(file) {
            continue;
        }
        let mut there = scene.files.remove(file).filter(|there| there.number == ready.number).unwrap_or_else(|| {
            let mut waiting = ready.take_parts();
            waiting.reverse();
            InScene { number: ready.number, waiting, meshes: Vec::new() }
        });
        while budget > 0
            && let Some(part) = there.waiting.pop()
        {
            budget = budget.saturating_sub(part.corners.len().max(1));
            let (layer, lines) = (part.layer, part.triangles.is_none());
            there.meshes.push((layer, lines, meshes.add(mesh(part))));
        }
        if there.waiting.is_empty() {
            ready.is_shown();
        }
        files.insert(file.clone(), there);
    }
    scene.files = files;

    let mut placed: HashMap<(String, PathBuf), Placed> = HashMap::new();
    for (index, drawing) in shown.iter().enumerate() {
        let key = (drawing.layout.clone(), drawing.file.clone());
        let file = &scene.files[&drawing.file];
        let before = scene.placed.remove(&key);
        // The file as it was goes on showing until all of the new one is there.
        let before = match before {
            Some(before) if before.number != file.number && !file.waiting.is_empty() => {
                placed.insert(key, before);
                continue;
            }
            Some(before) if before.number != file.number => {
                commands.entity(before.root).despawn();
                None
            }
            before => before,
        };
        let colour = Color::srgba(1.0, 1.0, 1.0, drawing.strength);
        let mut there = before.unwrap_or_else(|| Placed {
            root: commands.spawn((Transform::default(), Visibility::Hidden)).id(),
            number: file.number,
            material: materials.add(StandardMaterial { base_color: colour, unlit: true, alpha_mode: AlphaMode::Blend, cull_mode: None, ..default() }),
            entities: Vec::new(),
        });
        for (layer, lines, mesh) in file.meshes.iter().skip(there.entities.len()) {
            let part = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(there.material.clone()),
                    Transform::from_xyz(0.0, 0.0, height(&drawing.ready.order, *layer, *lines)),
                    Visibility::Hidden,
                    RenderLayers::layer(DRAWINGS),
                    NoFrustumCulling,
                    ChildOf(there.root),
                ))
                .id();
            there.entities.push((*layer, part));
        }
        if materials.get(&there.material).is_some_and(|material| material.base_color != colour)
            && let Some(mut material) = materials.get_mut(&there.material)
        {
            material.base_color = colour;
        }
        let place = &drawing.place;
        let metres = place.metres as f32;
        commands.entity(there.root).insert((
            Transform {
                translation: Vec3::new(place.at.x as f32, place.at.y as f32, LOWEST + APART * (index as f32).min(300.0)),
                rotation: Quat::from_rotation_z(place.turn_degrees.to_radians() as f32),
                scale: Vec3::new(metres, metres, 1.0),
            },
            if drawing.shows { Visibility::Inherited } else { Visibility::Hidden },
        ));
        for &(layer, part) in &there.entities {
            let on = drawing.layers.get(layer).copied().unwrap_or(true);
            commands.entity(part).insert(if on { Visibility::Inherited } else { Visibility::Hidden });
        }
        placed.insert(key, there);
    }
    for gone in std::mem::replace(&mut scene.placed, placed).into_values() {
        commands.entity(gone.root).despawn();
    }
    // The next parts go with the next frame, which nothing else may ask for.
    if scene.files.values().any(|file| !file.waiting.is_empty())
        && let Some(waker) = &ui.waker
    {
        waker();
    }
}
