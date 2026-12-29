//! Drawing the hall of the layout shown (ADR 0046, spec issue 416, L6): the areas kept clear
//! under the objects, the walls and pillars over them, in the colours agents' picture has them in
//! (`crabsim_top_view::look`), and what is chosen of it. Everything lies in the layout's own
//! coordinates under one entity, so putting the layout elsewhere moves that entity only, and a
//! hall that stays as it is costs nothing a frame. What it holds is worked out in
//! `crabsim_window::layouts` and `crabsim_window::hall`.

use crate::{seen_through, Ui, SELECTION};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::gizmos::config::{GizmoLineConfig, GizmoLineJoint};
use bevy::gizmos::retained::Gizmo;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use crabsim_model::{Hall, LayoutUse};
use crabsim_top_view::{look, PlacedHall};
use crabsim_window::hall::{self, Item};
use crabsim_window::view;

/// The layer of the scene the drawings are on too, which the camera sees also while a layout shows
/// alone.
const LAYER: usize = 1;

/// How high its parts lie: the areas above every drawing and below the objects, at 0, the pillars
/// and walls over the objects, so that one standing on a pillar shows, and under the MUs.
const AREAS: f32 = -1.0;
const EDGES: f32 = -0.9;
const PILLARS: f32 = 0.02;
const WALLS: f32 = 0.03;
const CHOSEN: f32 = 0.12;

/// The widths of its lines, in pixels.
const EDGE_WIDTH: f32 = 1.5;
const WALL_WIDTH: f32 = 3.0;

/// From how many pillars on a grid that is chosen is marked by the rectangle around it.
const MANY: usize = 400;

/// The hall as it was last drawn.
#[derive(Resource, Default)]
pub struct HallScene {
    revision: Option<u64>,
    root: Option<Entity>,
    /// The areas and walls, then the pillars, then what marks the chosen one: each drawn again on
    /// its own.
    parts: [Vec<Entity>; 3],
    hall: Hall,
    chosen: Option<Item>,
    materials: Option<(Handle<StandardMaterial>, Handle<StandardMaterial>)>,
}

fn mesh(corners: Vec<[f32; 3]>, triangles: Vec<u32>) -> Mesh {
    let count = corners.len();
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32, 0.0]; count])
        .with_inserted_indices(Indices::U32(triangles))
}

fn at(point: &view::Point, z: f32) -> [f32; 3] {
    [point.x as f32, point.y as f32, z]
}

fn closed(gizmo: &mut GizmoAsset, corners: &[view::Point], z: f32, colour: Color) {
    if !corners.is_empty() {
        gizmo.linestrip(corners.iter().chain(corners.first()).map(|corner| Vec3::from(at(corner, z))), colour);
    }
}

/// Brings the scene up to the hall the Layout panel shows.
pub fn draw_hall(
    mut commands: Commands,
    ui: Res<Ui>,
    mut scene: ResMut<HallScene>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut gizmos: ResMut<Assets<GizmoAsset>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if scene.revision == Some(ui.layouts.revision()) {
        return;
    }
    scene.revision = Some(ui.layouts.revision());
    let none = Hall::default();
    let (now, stands) = ui.layouts.hall_on_canvas().unwrap_or((&none, None));
    let chosen = ui.layouts.chosen().filter(|&item| hall::has(now, item));
    if scene.root.is_none() && now.is_empty() {
        return;
    }
    let scene = &mut *scene;
    let root = *scene.root.get_or_insert_with(|| commands.spawn((Transform::default(), Visibility::Inherited)).id());
    let (x, y, turn) = stands.map_or((0.0, 0.0, 0.0), |stands| (stands.position.x, stands.position.y, stands.rotation_degrees));
    commands.entity(root).insert(Transform::from_xyz(x as f32, y as f32, 0.0).with_rotation(Quat::from_rotation_z(turn.to_radians() as f32)));

    let (filled, solid) = scene.materials.get_or_insert_with(|| {
        let mut of = |colour, alpha_mode| materials.add(StandardMaterial { base_color: seen_through(colour), unlit: true, alpha_mode, cull_mode: None, ..default() });
        (of(look::KEEP_CLEAR, AlphaMode::Blend), of(look::PILLAR, AlphaMode::Opaque))
    });
    let mut lines = |commands: &mut Commands, gizmo: GizmoAsset, width: f32| {
        let line_config = GizmoLineConfig { width, joints: GizmoLineJoint::Miter, ..default() };
        commands.spawn((Gizmo { handle: gizmos.add(gizmo), line_config, ..default() }, RenderLayers::layer(LAYER), ChildOf(root))).id()
    };
    let areas_differ = scene.hall.outline != now.outline || scene.hall.keep_clear != now.keep_clear;
    let pillars_differ = scene.hall.pillars != now.pillars;
    let chosen_differs = scene.chosen != chosen || chosen.is_some() && (areas_differ || pillars_differ);
    let placed = if areas_differ || pillars_differ || chosen_differs { PlacedHall::of(now, &LayoutUse::default()) } else { PlacedHall::default() };
    let [areas, pillars, marks] = &mut scene.parts;
    if areas_differ {
        areas.drain(..).for_each(|gone| commands.entity(gone).despawn());
        let (mut corners, mut triangles, mut edges) = (Vec::new(), Vec::new(), GizmoAsset::default());
        for (_, area) in &placed.keep_clear {
            let first = corners.len() as u32;
            corners.extend(area.iter().map(|corner| at(corner, AREAS)));
            triangles.extend(hall::triangles(area).into_iter().flatten().map(|corner| first + corner));
            closed(&mut edges, area, EDGES, seen_through(look::KEEP_CLEAR_EDGE));
        }
        if !corners.is_empty() {
            areas.push(commands.spawn((Mesh3d(meshes.add(mesh(corners, triangles))), MeshMaterial3d(filled.clone()), RenderLayers::layer(LAYER), NoFrustumCulling, ChildOf(root))).id());
            areas.push(lines(&mut commands, edges, EDGE_WIDTH));
        }
        if !placed.outline.is_empty() {
            let mut walls = GizmoAsset::default();
            closed(&mut walls, &placed.outline, WALLS, seen_through(look::WALLS));
            areas.push(lines(&mut commands, walls, WALL_WIDTH));
        }
    }
    if pillars_differ {
        pillars.drain(..).for_each(|gone| commands.entity(gone).despawn());
        if !placed.pillars.is_empty() {
            let corners = placed.pillars.iter().flatten().map(|corner| at(corner, PILLARS)).collect();
            let triangles = (0..placed.pillars.len() as u32).flat_map(|pillar| [0, 1, 2, 0, 2, 3].map(|corner| pillar * 4 + corner)).collect();
            pillars.push(commands.spawn((Mesh3d(meshes.add(mesh(corners, triangles))), MeshMaterial3d(solid.clone()), RenderLayers::layer(LAYER), NoFrustumCulling, ChildOf(root))).id());
        }
    }
    if chosen_differs {
        marks.drain(..).for_each(|gone| commands.entity(gone).despawn());
        if let Some(item) = chosen {
            let mut mark = GizmoAsset::default();
            match item {
                Item::Area(index) => closed(&mut mark, &placed.keep_clear[index].1, CHOSEN, SELECTION),
                Item::Pillars(index) => {
                    let alone = Hall { pillars: vec![now.pillars[index]], ..Hall::default() };
                    if hall::count(&now.pillars[index]) > MANY {
                        let around = hall::extent(&alone).map(hall::corners_of).unwrap_or_default();
                        let around: Vec<view::Point> = around.into_iter().map(|corner| view::Point { x: corner.x, y: corner.y }).collect();
                        closed(&mut mark, &around, CHOSEN, SELECTION);
                    } else {
                        PlacedHall::of(&alone, &LayoutUse::default()).pillars.iter().for_each(|corners| closed(&mut mark, corners, CHOSEN, SELECTION));
                    }
                }
            }
            marks.push(lines(&mut commands, mark, EDGE_WIDTH));
        }
    }
    scene.chosen = chosen;
    if areas_differ || pillars_differ || scene.hall != *now {
        scene.hall = now.clone();
    }
}
