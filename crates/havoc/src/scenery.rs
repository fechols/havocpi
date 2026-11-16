//! World-anchored scenery, emitted before projection by the SCENERY overlay.
//! Decorative crossings deliberately have no gameplay objects or collision state.
use crate::assets::{Segment, StageInfo, TERRESTRIAL_THEMES};
use crate::game::STATIC_SKY;
use crate::{GeometrySink, Vec3, EXTERIOR_TERRAIN};
#[cfg(test)]
mod cave_tests;
mod space;

/// Native scenery always writes the renderer's bounded staging buffer. Keeping
/// that type concrete also keeps the opaque tail ABI to two thin references.
/// Host captures retain the same geometry API through their trait object.
#[cfg(target_arch = "mos")]
pub type SceneSink<'a> = crate::render::SceneryStage<'a>;
#[cfg(not(target_arch = "mos"))]
pub type SceneSink<'a> = dyn GeometrySink + 'a;

pub(crate) const BACKDROP_CAMERA_Y: i16 = 40;
#[cfg_attr(target_arch = "mos", link_section = ".tables.scenery_data")]
pub(crate) static SKY_COLORS: [u8; TERRESTRIAL_THEMES] = [14, 8, 11, 6, 0, 12, 8, 11, 6, 6, 10, 6];

/// Frame setup selects this color while the SCENERY overlay is loaded.
#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_extra")]
pub fn sky_color(theme: u8, transition: Option<(u8, u16)>) -> u8 {
    if theme >= crate::assets::FIRST_ORBITAL_THEME {
        return 0;
    }
    if let Some((next, elapsed)) = transition {
        if next >= crate::assets::FIRST_ORBITAL_THEME {
            return if elapsed < 80 {
                SKY_COLORS[theme as usize]
            } else if elapsed < 180 {
                6
            } else {
                0
            };
        }
    }
    let from = SKY_COLORS[theme as usize];
    if let Some((next_theme, elapsed)) = transition {
        let to = SKY_COLORS[next_theme as usize];
        if next_theme == 4 {
            // The moving mouth supplies its own dark interior. Change the
            // bitmap background only once the entrance covers the whole sky.
            return if elapsed < 399 { from } else { to };
        }
        if theme == 4 {
            return cave_light(to, elapsed);
        }
        if from == to || elapsed < 100 {
            from
        } else if elapsed < 200 {
            14
        } else if elapsed < 300 {
            12
        } else {
            to
        }
    } else {
        from
    }
}

#[test]
fn cave_sky_follows_the_mouth_instead_of_the_generic_midpoint() {
    assert_eq!(sky_color(0, Some((4, 0))), SKY_COLORS[0]);
    assert_eq!(sky_color(0, Some((4, 100))), SKY_COLORS[0]);
    assert_eq!(sky_color(0, Some((4, 199))), SKY_COLORS[0]);
    assert_eq!(sky_color(0, Some((4, 200))), SKY_COLORS[0]);
    assert_eq!(sky_color(0, Some((4, 399))), 0);
    assert_eq!(sky_color(4, Some((1, 0))), 0);
    assert_eq!(sky_color(4, Some((1, 100))), 8);
    assert_eq!(sky_color(4, Some((1, 200))), 8);
}

/// Bound on authored scenery records before culling and near-plane clipping.
/// This limits staging; the projected count determines foreground capacity.
#[inline(always)]
pub fn raw_face_limit(transition: Option<(u8, u16)>) -> u16 {
    if matches!(transition, Some((1, _))) {
        // Cave exit retains both backdrops while lifting the roof. The raw
        // staging allocation already holds 96; no foreground RAM is added.
        96
    } else if transition.is_some() {
        80
    } else {
        70
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    left: i16,
    right: i16,
    edge: i16,
    lane: i16,
    style: u8,
}

#[inline(never)]
// Standalone arithmetic uses resident table space to keep SCENERY bounded.
#[cfg_attr(target_arch = "mos", link_section = ".tables.scenery_weight")]
fn weight(elapsed: u16) -> i16 {
    if elapsed >= 399 {
        256
    } else {
        ((elapsed * 41) >> 6) as i16
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_aux")]
fn blend(a: i16, b: i16, amount: i16) -> i16 {
    a + crate::math::mul_q8(b - a, amount)
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_aux")]
pub(crate) fn terrain_palette(style: u8) -> u16 {
    TERRAIN_PALETTES[style as usize]
}

// These small, immutable lookups use resident table space instead of being
// transferred with every scenery frame. The linker checks their shared budget.
#[cfg_attr(target_arch = "mos", link_section = ".tables.scenery_data")]
static TERRAIN_PALETTES: [u16; TERRESTRIAL_THEMES] = [
    0x0d05, 0x080c, 0x060c, 0x0c0b, 0x060b, 0x0b0f, 0x0908, 0x020c, 0x0e0b, 0x0b09, 0x0908, 0x0b09,
];
#[cfg_attr(target_arch = "mos", link_section = ".tables.scenery_data")]
static GROUND_COLORS: [u8; TERRESTRIAL_THEMES] = [5, 9, 12, 14, 6, 11, 11, 12, 14, 12, 9, 14];
#[cfg_attr(target_arch = "mos", link_section = ".tables.scenery_data")]
static GROUND_SHADES: [u8; TERRESTRIAL_THEMES] = [13, 11, 11, 6, 14, 12, 12, 15, 15, 9, 2, 15];
static PROFILE: [u8; 16] = [0, 1, 3, 2, 1, 0, 2, 4, 3, 1, 0, 1, 2, 4, 2, 1];
#[cfg_attr(target_arch = "mos", link_section = ".tables.scenery_data")]
static HEIGHT_BASE: [i16; TERRESTRIAL_THEMES] = [-105, 96, -105, -105, -70, -80, -60, -40, -90, -100, 72, -105];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.data")]
static HEIGHT_RISE: [u8; TERRESTRIAL_THEMES * 5] = [
    0, 32, 64, 96, 128, // lowland
    0, 16, 32, 48, 64, // canyon
    0, 16, 32, 48, 64, // fortress
    0, 16, 32, 48, 64, // coast
    0, 48, 96, 144, 192, // crystal
    0, 48, 96, 144, 192, // ash
    0, 24, 48, 72, 96, // foundry
    0, 32, 64, 96, 128, // citadel
    0, 40, 80, 120, 160, // storm
    0, 48, 96, 144, 192, // meteor
    0, 22, 44, 66, 88, // gate canyon: deeper notches up to the same rim
    0, 24, 48, 72, 96, // assault coast: choppier swell
];

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_extra")]
pub(crate) fn terrain_height(row: u16, right: bool, style: u8) -> i16 {
    let phase = row.wrapping_add(if right { 7 } else { 0 });
    let height = PROFILE[(phase & 15) as usize];
    // The five possible rises fit in a byte. Sampling a compact table keeps
    // the native path identical for every theme without per-sample branches.
    let base = HEIGHT_BASE[style as usize];
    let rise = HEIGHT_RISE[(style * 5 + height) as usize];
    base + rise as i16
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn row_at(row: u16, start: u16, info: &StageInfo, legacy: bool) -> Row {
    let tick = row * 64;
    let mut from = info.theme;
    let mut to = from;
    let mut amount = 0;
    if !legacy {
        if start > 0 && tick < start {
            from = info.previous_theme;
            to = info.theme;
            amount = weight(tick.saturating_sub(start - 400));
        } else if info.next_theme < crate::assets::FIRST_ORBITAL_THEME && tick >= start + 3750 {
            to = info.next_theme;
            amount = weight(tick - start - 3750);
        }
    }
    // The carrier themes fly over open water; both canyons keep their walls.
    let lane = |theme| if !legacy && (theme == 3 || theme == 11) { 320 } else { 145 };
    let edge = |theme| if theme == 1 || theme == 10 { 190 } else { 640 };
    // Most frames contain one terrain style. Avoid duplicate samples and blends.
    if from == to {
        return Row {
            left: terrain_height(row, false, from),
            right: terrain_height(row, true, from),
            edge: edge(from),
            lane: lane(from),
            style: from,
        };
    }
    Row {
        left: blend(
            terrain_height(row, false, from),
            terrain_height(row, false, to),
            amount,
        ),
        right: blend(
            terrain_height(row, true, from),
            terrain_height(row, true, to),
            amount,
        ),
        edge: blend(edge(from), edge(to), amount),
        lane: blend(lane(from), lane(to), amount),
        style: if amount < 128 { from } else { to },
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn triangle(sink: &mut SceneSink<'_>, mut points: [Vec3; 3], color: u8, camera_y: i16) {
    for point in &mut points {
        point.y = point.y.saturating_sub(camera_y);
    }
    // This private helper packs the exterior tag above the palette nibble to
    // keep its native calling convention compact. Public emissions stay separate.
    sink.triangle(
        points[0],
        points[1],
        points[2],
        color & 15,
        color & EXTERIOR_TERRAIN,
    );
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn strip(
    sink: &mut SceneSink<'_>,
    x0: [i16; 2],
    y0: [i16; 2],
    x1: [i16; 2],
    y1: [i16; 2],
    z: [i16; 2],
    colors: [u8; 2],
    camera_y: i16,
    flags: u8,
) {
    let a = Vec3 {
        x: x0[0],
        y: y0[0],
        z: z[0],
    };
    let mut b = Vec3 {
        x: x1[0],
        y: y1[0],
        z: z[0],
    };
    let c = Vec3 {
        x: x1[1],
        y: y1[1],
        z: z[1],
    };
    let mut d = Vec3 {
        x: x0[1],
        y: y0[1],
        z: z[1],
    };
    // Terrain is an upper surface. Mirrored shoulders have opposite X order;
    // author both with an upward normal, independently of the camera.
    let mut colors = colors;
    // Use both ends: a cap can have zero width at just one transition row.
    if flags & EXTERIOR_TERRAIN != 0 && x0[0] + x0[1] < x1[0] + x1[1] {
        core::mem::swap(&mut b, &mut d);
        colors.swap(0, 1);
    }
    let points = [a, b, c, d];
    for face in 0..2 {
        triangle(
            sink,
            [points[0], points[face + 1], points[face + 2]],
            colors[face] | flags,
            camera_y,
        );
    }
}

// Keep both sides in one native body. Inlining this sizeable strip setup into
// the two-element side loop duplicates its branch and argument-marshalling code.
#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_extra")]
fn emit_side(
    sink: &mut SceneSink<'_>,
    first: &Row,
    last: &Row,
    right: bool,
    z: [i16; 2],
    facets: [u8; 2],
    camera_y: i16,
) {
    let heights = if right {
        [first.right, last.right]
    } else {
        [first.left, last.left]
    };
    let mut edges = [first.edge, last.edge];
    let mut lanes = [first.lane, last.lane];
    if !right {
        edges[0] = -edges[0];
        edges[1] = -edges[1];
        lanes[0] = -lanes[0];
        lanes[1] = -lanes[1];
    }
    strip(
        sink,
        lanes,
        [-105; 2],
        edges,
        heights,
        z,
        facets,
        camera_y,
        EXTERIOR_TERRAIN,
    );
    if first.edge < 640 || last.edge < 640 {
        strip(
            sink,
            edges,
            heights,
            [if right { 640 } else { -640 }; 2],
            heights,
            z,
            facets,
            camera_y,
            EXTERIOR_TERRAIN,
        );
    } else if matches!(first.style, 2 | 6 | 7) && first.style == last.style {
        // World-anchored runway ends remain outside the canyon caps, so both
        // details never consume the same face reservation.
        strip(
            sink,
            [if right { 95 } else { -95 }; 2],
            [-103; 2],
            [if right { 100 } else { -100 }; 2],
            [-103; 2],
            z,
            [15; 2],
            camera_y,
            EXTERIOR_TERRAIN,
        );
    }
}

/// Emit camera-space triangles. Legacy mode preserves title and attract terrain.
/// Gameplay samples every terrain edge from its absolute world row, including
/// incoming land ahead of a bridge and the terrain left behind its far end.
/// Backdrop faces carry STATIC_SKY; the projector applies the sky parallax.
/// `fraction` is twelfths of a rail unit beyond `scene_ticks` (and beyond
/// the crossing's elapsed units), so the scenery scrolls on every tick of a
/// game that ticks faster than the rail counts; always 0 at 50 Hz.
#[inline(always)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
#[allow(clippy::too_many_arguments)]
pub fn emit(
    sink: &mut SceneSink<'_>,
    segment: &Segment<'_>,
    scene_ticks: u16,
    fraction: u8,
    section: u8,
    transition: Option<(u8, u16)>,
    camera_y: i16,
    legacy: bool,
) {
    let context = Decoration {
        scene_ticks,
        fraction,
        elapsed: transition.map_or(400, |(_, tick)| tick),
        camera_y,
        stage: section,
        info: segment.stage_info(),
        ground_color: segment.ground_color(),
        legacy,
    };
    if context.info.theme >= crate::assets::FIRST_ORBITAL_THEME || (transition.is_some() && context.info.bridge_profile == 3) {
        decoration(sink, &context);
        return;
    }
    land(sink, &context, 0);
    if transition.is_some() {
        decoration(sink, &context);
    }
}

/// Move the clock by complete terrain periods. Heights repeat every sixteen
/// rows and alternating floor shades every two, so this preserves old pixels.
#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_aux")]
fn stage_origin(section: u8, legacy: bool) -> u16 {
    if section == 0 {
        0
    } else {
        1024 + (section as u16 * if legacy { 678 } else { 54 } & 1023)
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn land(sink: &mut SceneSink<'_>, context: &Decoration, drop: i16) {
    let Decoration {
        scene_ticks: local,
        fraction: _,
        elapsed,
        camera_y,
        stage: section,
        info,
        ground_color,
        legacy,
    } = *context;
    let stage_start = stage_origin(section, legacy);
    let scene_ticks = stage_start + local;
    let camera_y = camera_y + drop;
    let transition = elapsed < 400 && info.next_theme < crate::assets::FIRST_ORBITAL_THEME;
    let row = scene_ticks >> 6;
    let offset = ((scene_ticks & 63) * 8) as i16 + context.fine(8);
    let mut first = row_at(row, stage_start, &info, legacy);
    for band in 0..4i16 {
        let world_row = row + band as u16;
        let last = row_at(world_row + 1, stage_start, &info, legacy);
        let color = if legacy {
            ground_color
        } else {
            GROUND_COLORS[first.style as usize]
        };
        let shade = if world_row & 1 == 0 {
            color
        } else if legacy {
            if color == 5 {
                13
            } else {
                11
            }
        } else {
            GROUND_SHADES[first.style as usize]
        };
        let palette = terrain_palette(first.style);
        let facets = [palette as u8, (palette >> 8) as u8];
        let z = [40 + band * 512 - offset, 552 + band * 512 - offset];
        strip(
            sink,
            [-first.lane, -last.lane],
            [-105; 2],
            [first.lane, last.lane],
            [-105; 2],
            z,
            [shade; 2],
            camera_y,
            EXTERIOR_TERRAIN,
        );
        for right in [false, true] {
            emit_side(sink, &first, &last, right, z, facets, camera_y);
        }
        first = last;
    }
    backdrop(sink, &info, if transition { elapsed } else { 400 }, drop);
}

/// Ordinary crossings morph their backdrop. A cave has a separate entrance
/// silhouette, so rock never turns into a cloud or collapses into a mountain.
#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn backdrop(sink: &mut SceneSink<'_>, info: &StageInfo, elapsed: u16, drop: i16) {
    let transition = elapsed < 400 && info.next_theme < crate::assets::FIRST_ORBITAL_THEME;
    if transition && (info.theme == 4 || info.next_theme == 4) && elapsed > 0 && elapsed < 399 {
        cave_backdrop(sink, info, elapsed);
        return;
    }
    for face in 0..14 {
        let (mut points, mut color) = backdrop_face(info.theme, face);
        if transition {
            let (destination, next_color) = backdrop_face(info.next_theme, face);
            let amount = weight(elapsed);
            for corner in 0..3 {
                points[corner].x = blend(points[corner].x, destination[corner].x, amount);
                points[corner].y = blend(points[corner].y, destination[corner].y, amount);
                points[corner].z = blend(points[corner].z, destination[corner].z, amount);
            }
            if elapsed >= 200 {
                color = next_color;
            }
        }
        if drop != 0 {
            for point in &mut points {
                point.y -= drop;
            }
        }
        // STATIC_SKY marks the far backdrop for the projector's parallax
        // drift, also while a crossing blends it, so the drift never jumps.
        sink.triangle(points[0], points[1], points[2], color, STATIC_SKY);
    }
}

// The same luminance steps as the victory fade, reversed for daylight beyond
// the cave. Keep the small table in SCENERY: victory GEOMETRY is not loaded here.
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_extra.data")]
static CAVE_LIGHT: [[u8; 16]; 5] = [
    [0, 11, 0, 0, 0, 0, 0, 11, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 11, 0, 11, 0, 0, 0, 11, 0, 0, 11, 0, 0, 0, 0, 0],
    [0, 12, 0, 9, 11, 11, 0, 9, 11, 0, 9, 0, 0, 9, 0, 11],
    [0, 15, 2, 14, 9, 9, 6, 8, 9, 11, 8, 11, 11, 5, 6, 12],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
];

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_extra")]
fn cave_light(color: u8, elapsed: u16) -> u8 {
    if elapsed == 0 {
        0
    } else if elapsed >= 100 {
        color
    } else {
        CAVE_LIGHT[(elapsed / 20) as usize][color as usize]
    }
}

/// A shared projected-space pose keeps crystals attached despite their three
/// different depths. Positive camera Y moves upward. Preserve Z, including
/// the ceiling's occlusion of the farther crystal roots.
/// These helpers occupy retired pixel workspace, keeping the composed
/// scenery images inside their existing execution window.
#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_aux")]
fn cave_pose(points: &mut [Vec3; 3], elapsed: u16, entering: bool) {
    let amount = weight(elapsed);
    let scale = if entering {
        64 + crate::math::mul_q8(192, amount)
    } else {
        256
    };
    // Entry starts ~200 pixels below its final pose (top below the viewport).
    // Exit travels ~150 pixels: even the wall feet clear the top with parallax.
    let rise = if entering {
        -(384 - amount - amount / 2)
    } else {
        crate::math::mul_q8(288, amount)
    };
    for point in points {
        point.x = crate::math::mul_q8(point.x, scale);
        point.y = crate::math::mul_q8(point.y, scale) + crate::math::mul_q8(point.z, rise);
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery_aux")]
fn far_backdrop_face(sink: &mut SceneSink<'_>, mut points: [Vec3; 3], color: u8) {
    // Double both position and replay parallax. Projection stays identical,
    // while even the outdoor horizon sorts behind the farthest crystal.
    for point in &mut points {
        point.x *= 2;
        point.y *= 2;
        point.z *= 2;
    }
    sink.triangle(
        points[0],
        points[1],
        points[2],
        color,
        STATIC_SKY | crate::render::DOUBLE_SKY_DEPTH,
    );
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn cave_backdrop(sink: &mut SceneSink<'_>, info: &StageInfo, elapsed: u16) {
    let entering = info.next_theme == 4;
    let outside = if entering {
        info.theme
    } else {
        info.next_theme
    };
    for face in 0..14 {
        let (points, color) = backdrop_face(outside, face);
        far_backdrop_face(
            sink,
            points,
            if entering {
                color
            } else {
                cave_light(color, elapsed)
            },
        );
    }
    if entering {
        // Black fills only the approaching silhouette, behind its rock and
        // crystals but in front of the outdoor backdrop. The floor remains
        // ordinary foreground terrain. Never lift this mask during exit.
        let corners = [
            Vec3 {
                x: -2816,
                y: -2048,
                z: 2350,
            },
            Vec3 {
                x: -2816,
                y: 1992,
                z: 2350,
            },
            Vec3 {
                x: 2816,
                y: 1992,
                z: 2350,
            },
            Vec3 {
                x: 2816,
                y: -2048,
                z: 2350,
            },
        ];
        for face in 0..2 {
            let mut points = [corners[0], corners[face + 1], corners[face + 2]];
            cave_pose(&mut points, elapsed, true);
            far_backdrop_face(sink, points, 0);
        }
    }
    for face in 0..14 {
        let (mut points, color) = backdrop_face(4, face);
        cave_pose(&mut points, elapsed, entering);
        sink.triangle(points[0], points[1], points[2], color, STATIC_SKY);
    }
}

#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.data")]
pub(crate) static HORIZON_COLORS: [[u8; 2]; TERRESTRIAL_THEMES] = [
    [15, 6],
    [12, 11],
    [15, 12],
    [12, 11],
    [6, 11],
    [11, 9],
    [11, 9],
    [10, 2],
    [11, 0],
    [10, 4],
    [8, 2],
    [10, 4],
];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.data")]
pub(crate) static CLOUD_COLORS: [[u8; 2]; TERRESTRIAL_THEMES] = [
    [1, 15],
    [7, 10],
    [15, 12],
    [10, 4],
    [3, 14],
    [11, 0],
    [7, 10],
    [15, 12],
    [1, 15],
    [15, 4],
    [7, 15],
    [1, 15],
];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.data")]
#[rustfmt::skip]
pub(crate) static HORIZONS: [[[i8; 2]; 15]; TERRESTRIAL_THEMES] = [
    [[-88, -34], [-67, 25], [-43, -34], [-88, -34], [-41, 17], [-16, -34], [-32, -34], [28, 16], [52, -34], [1, -34], [61, 16], [88, -34], [62, -34], [87, 16], [88, -34]],
    [[-88, -34], [-88, 36], [-72, -34], [-88, -34], [-62, 36], [-2, -34], [-77, -34], [-17, 36], [29, -34], [-51, -34], [9, 14], [69, -34], [25, -34], [85, 36], [88, -34]],
    [[-88, -34], [-50, 10], [-50, -34], [-88, -34], [-88, 10], [-50, 10], [-30, -34], [88, 10], [88, -34], [-30, -34], [-30, 10], [88, 10], [-56, -34], [-40, 24], [-24, -34]],
    [[-88, -34], [-86, 29], [-26, -34], [-88, -34], [-60, 14], [-32, -34], [-44, -34], [16, 23], [76, -34], [-18, -34], [42, 13], [88, -34], [15, -34], [69, 32], [88, -34]],
    // Cave: two sloping walls meet a connected, three-facet ceiling. The
    // farther hanging crystals are naturally masked where they enter the rock.
    [[-88, -34], [-88, 127], [-48, 58], [-88, 127], [0, 74], [-48, 58], [-88, 127], [88, 127], [0, 74], [0, 74], [88, 127], [48, 58], [48, 58], [88, 127], [88, -34]],
    [[-88, -34], [-82, 36], [-22, -34], [-88, -34], [-42, 18], [18, -34], [-75, -34], [-15, 16], [45, -34], [-28, -34], [32, 19], [88, -34], [-2, -34], [58, 9], [88, -34]],
    [[-88, -34], [-46, 28], [-46, -34], [-88, -34], [-88, 28], [-46, 28], [-26, -34], [88, 11], [88, -34], [-26, -34], [-26, 11], [88, 11], [-52, -34], [-36, 36], [-20, -34]],
    [[-88, -34], [18, 11], [18, -34], [-88, -34], [-88, 11], [18, 11], [38, -34], [88, 10], [88, -34], [38, -34], [38, 10], [88, 10], [12, -34], [28, 36], [44, -34]],
    [[-88, -34], [-79, 33], [-19, -34], [-88, -34], [-45, 36], [15, -34], [-79, -34], [-19, 10], [41, -34], [-15, -34], [28, 16], [88, -34], [1, -34], [61, 9], [88, -34]],
    [[-88, -34], [-88, 17], [-63, -34], [-88, -34], [-62, 17], [-2, -34], [-66, -34], [-6, 22], [54, -34], [-38, -34], [22, 23], [82, -34], [32, -34], [55, 26], [88, -34]],
    [[-88, -34], [-83, 17], [-59, -34], [-88, -34], [-57, 3], [3, -34], [-33, -34], [27, 3], [87, -34], [-7, -34], [53, 8], [88, -34], [19, -34], [79, 36], [88, -34]],
    [[-88, -34], [-70, 21], [-10, -34], [-88, -34], [-44, 5], [16, -34], [-74, -34], [-14, 20], [46, -34], [-15, -34], [45, 9], [88, -34], [11, -34], [71, 3], [88, -34]],
];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.data")]
pub(crate) static CLOUD_CENTERS: [[[i8; 3]; 3]; TERRESTRIAL_THEMES] = [
    [[-70, 48, 96], [-85, 109, 112], [99, 65, 127]],
    [[-56, 91, 96], [-34, 109, 112], [32, 70, 127]],
    [[-42, 91, 96], [-27, 109, 112], [-10, 126, 127]],
    [[-58, 25, 96], [-73, 51, 112], [87, 88, 127]],
    [[-48, 106, 96], [4, 121, 112], [75, 125, 127]],
    [[-51, 91, 96], [66, 109, 112], [80, 46, 127]],
    [[-52, 94, 96], [46, 112, 112], [99, 127, 127]],
    [[-50, 91, 96], [27, 109, 112], [57, 126, 127]],
    [[-50, 91, 96], [-11, 56, 112], [79, 126, 127]],
    [[-63, 91, 96], [78, 109, 112], [92, 40, 127]],
    [[-62, 54, 96], [-76, 109, 112], [43, 70, 127]],
    [[-60, 59, 96], [11, 95, 112], [95, 87, 127]],
];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.data")]
pub(crate) static CLOUD_OUTLINES: [[[i8; 2]; 5]; TERRESTRIAL_THEMES] = [
    [[-18, 0], [-11, 11], [4, 16], [18, 1], [14, -8]],
    [[-18, 0], [-11, 11], [4, 16], [18, 1], [14, -8]],
    [[-46, 0], [-28, 11], [9, 16], [46, 1], [34, -8]],
    [[-30, 0], [-18, 11], [6, 16], [30, 1], [23, -8]],
    // Start at the left shoulder and follow the same clockwise outline as
    // cloud fans. Shared vertices stay shared while clouds become crystals.
    [[-11, -48], [-16, 0], [18, 0], [8, -38], [0, -68]],
    [[-37, 0], [-22, 11], [7, 16], [37, 1], [28, -8]],
    [[-18, 0], [-11, 9], [4, 13], [18, 1], [14, -6]],
    [[-18, 0], [-11, 11], [4, 16], [18, 1], [14, -8]],
    [[-38, 0], [-23, 11], [8, 16], [38, 1], [28, -8]],
    [[-25, 0], [-15, 11], [5, 16], [25, 1], [18, -8]],
    [[-26, 0], [-16, 11], [5, 16], [26, 1], [20, -8]],
    [[-18, 0], [-11, 9], [4, 13], [18, 1], [14, -6]],
];

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
pub(crate) fn backdrop_face(section: u8, face: u8) -> ([Vec3; 3], u8) {
    let theme = section as usize;
    // Retain checked entry bounds before forming compact table addresses. The
    // zero-sized face slots validate without adding another resident lookup.
    let _ = HORIZON_COLORS[theme];
    let _ = [(); 14][face as usize];
    let (outline, center, first, second, depth, color, camera_y): (
        &[[i8; 2]],
        [i8; 3],
        u8,
        u8,
        i16,
        u8,
        i16,
    );
    if face < 5 {
        // All themes contain exactly 15 contiguous vertices. Multiplying the
        // bounded theme in a byte avoids the native wide multiply by 30.
        let vertices = section * 15;
        // SAFETY: theme < FIRST_ORBITAL_THEME above; each selected row contains 15 [i8; 2]s.
        outline = unsafe {
            core::slice::from_raw_parts(
                HORIZONS.as_ptr().cast::<[i8; 2]>().add(vertices as usize),
                15,
            )
        };
        center = [0; 3];
        first = face * 3;
        second = first + 1;
        depth = 2350;
        color = HORIZON_COLORS[theme][(face & 1) as usize];
        camera_y = BACKDROP_CAMERA_Y;
    } else {
        let cloud = if face >= 11 {
            2
        } else if face >= 8 {
            1
        } else {
            0
        };
        let facet = face - 5 - cloud * 3;
        let outline_offset = section * 10;
        let center_offset = section * 9 + cloud * 3;
        // SAFETY: theme < FIRST_ORBITAL_THEME and cloud is 0..=2. Array rows are contiguous,
        // byte-aligned, and the bounded offsets select complete rows/centers.
        unsafe {
            outline = core::slice::from_raw_parts(
                CLOUD_OUTLINES
                    .as_ptr()
                    .cast::<i8>()
                    .add(outline_offset as usize)
                    .cast::<[i8; 2]>(),
                5,
            );
            center = *CLOUD_CENTERS
                .as_ptr()
                .cast::<i8>()
                .add(center_offset as usize)
                .cast::<[i8; 3]>();
        }
        first = 0;
        second = facet + 1;
        depth = center[2] as i16 * 32;
        color = CLOUD_COLORS[theme][(facet == 2) as usize];
        camera_y = 0;
    }
    let points = core::array::from_fn(|corner| {
        let vertex = if corner == 0 {
            first as usize
        } else {
            second as usize + corner - 1
        };
        let xy = outline[vertex];
        Vec3 {
            x: (center[0] as i16 + xy[0] as i16) * 32,
            y: (center[1] as i16 + xy[1] as i16) * 16 - camera_y,
            z: depth,
        }
    });
    (points, color)
}

/// Immutable inputs shared by each separately composed decoration tail.
#[repr(C)]
pub struct Decoration {
    scene_ticks: u16,
    /// Twelfths of a rail unit travelled beyond `scene_ticks` and `elapsed`.
    fraction: u8,
    elapsed: u16,
    camera_y: i16,
    stage: u8,
    info: StageInfo,
    ground_color: u8,
    legacy: bool,
}

impl Decoration {
    /// The distance covered since the last whole rail unit by something
    /// moving `per_unit` a unit.
    #[inline(always)]
    fn fine(&self, per_unit: i16) -> i16 {
        self.fraction as i16 * per_unit / 12
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery")]
fn decoration(sink: &mut SceneSink<'_>, context: &Decoration) {
    #[cfg(target_arch = "mos")]
    unsafe {
        extern "Rust" {
            fn scenic_decoration(sink: &mut SceneSink<'_>, context: &Decoration);
        }
        scenic_decoration(sink, context);
    }
    #[cfg(not(target_arch = "mos"))]
    {
        if context.info.theme >= crate::assets::FIRST_ORBITAL_THEME {
            let theme = if context.elapsed >= 200 && context.elapsed < 400 {
                context.info.next_theme
            } else {
                context.info.theme
            };
            match theme {
                12 => space::scenic_asteroid(sink, context),
                13 => space::scenic_moon(sink, context),
                14 => space::scenic_graveyard(sink, context),
                15 => space::scenic_shipyard(sink, context),
                16 => space::scenic_carrier(sink, context),
                _ => space::scenic_gate(sink, context),
            }
        } else {
            match context.info.bridge_profile {
                0 => scenic_wildlife(sink, context),
                1 => scenic_transport(sink, context),
                2 => scenic_meteors(sink, context),
                _ => space::scenic_ascent(sink, context),
            }
        }
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", no_mangle)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.wildlife.entry")]
pub fn scenic_wildlife(sink: &mut SceneSink<'_>, context: &Decoration) {
    wildlife(sink, context);
}
#[inline(never)]
#[cfg_attr(target_arch = "mos", no_mangle)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.transport.entry")]
pub fn scenic_transport(sink: &mut SceneSink<'_>, context: &Decoration) {
    transport(sink, context.elapsed, context.camera_y);
}
#[inline(never)]
#[cfg_attr(target_arch = "mos", no_mangle)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.meteors.entry")]
pub fn scenic_meteors(sink: &mut SceneSink<'_>, context: &Decoration) {
    meteors(sink, context.elapsed);
}

#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.wildlife.data")]
static CREATURE_POINTS: [[i8; 3]; 25] = [
    [-48, 32, -12],
    [48, 32, -12],
    [53, 62, 0],
    [-45, 68, 0],
    [38, 72, 17],
    [-33, 78, 17],
    [40, 55, 0],
    [60, 55, 0],
    [78, 100, 0],
    [62, 100, 0],
    [65, 96, -5],
    [98, 96, -5],
    [98, 110, -5],
    [70, 110, -5],
    [-90, 68, 5],
    [-40, 60, 12],
    [-30, 73, 5],
    [-15, 88, 5],
    [-5, 70, 5],
    [5, 70, 5],
    [18, 83, 5],
    [28, 68, 5],
    [86, 104, -8],
    [89, 104, -8],
    [87, 106, -8],
];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.wildlife.data")]
static CREATURE_FACES: [[u8; 4]; 12] = [
    [0, 2, 1, 0],
    [0, 3, 2, 0],
    [3, 4, 2, 1],
    [3, 5, 4, 1],
    [6, 8, 7, 0],
    [6, 9, 8, 1],
    [10, 12, 11, 0],
    [10, 13, 12, 1],
    [3, 15, 14, 0],
    [16, 17, 18, 1],
    [19, 20, 21, 1],
    [22, 24, 23, 2],
];
// Layered camera-facing artwork: retain the original facets' mean depths,
// without tilting their planes away from the camera as the animal crosses.
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.wildlife.data")]
static CREATURE_DEPTHS: [i8; 12] = [-8, -4, 5, 11, 0, 0, -5, -5, 5, 5, 5, -8];

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.wildlife")]
fn wildlife(sink: &mut SceneSink<'_>, context: &Decoration) {
    let Decoration {
        scene_ticks,
        elapsed,
        camera_y,
        stage,
        info,
        ..
    } = *context;
    // This crossing is fixed in the world: the camera closes eight units/tick.
    // It enters and leaves beyond the viewport, so no visible actor pops at a cut.
    let z = 3000 - elapsed as i16 * 8 - context.fine(8);
    let x = -3200 + elapsed as i16 * 16 + context.fine(16);
    if z > 180 {
        let row = row_at(
            (stage_origin(stage, false) + scene_ticks + (z as u16 / 8)) >> 6,
            stage_origin(stage, false),
            &info,
            false,
        );
        let height = if x < 0 { row.left } else { row.right };
        let lateral = x.abs();
        let floor = if lateral <= row.lane {
            -105
        } else if lateral >= row.edge {
            height
        } else {
            // The slope's fraction in Q8 from the bounded division kernel and
            // one Q8 product: 16-bit, within a unit of the 32-bit quotient.
            let t = crate::math::div_u32_u16(
                ((lateral - row.lane) as u32) << 8,
                (row.edge - row.lane) as u16,
            ) as i16;
            -105 + crate::math::mul_q8(height + 105, t)
        };
        let palette = [7, 1, 0];
        for leg in 0..4u8 {
            let hip = if leg & 1 == 0 { -65 } else { 65 };
            let depth = if leg < 2 { 20 } else { -20 };
            let stride = crate::math::sin8(
                (elapsed as u8)
                    .wrapping_mul(5)
                    .wrapping_add(if (leg ^ (leg >> 1)) & 1 == 0 { 0 } else { 128 }),
            ) / 6;
            strip(
                sink,
                [x + hip - 8, x + hip + stride - 7],
                [floor + 70, floor],
                [x + hip + 8, x + hip + stride + 7],
                [floor + 70, floor],
                [z + depth, z + depth + 1],
                [palette[0]; 2],
                camera_y,
                0,
            );
        }
        for (index, face) in CREATURE_FACES.iter().enumerate() {
            let points = core::array::from_fn(|corner| {
                let p = CREATURE_POINTS[face[corner] as usize];
                Vec3 {
                    x: x + p[0] as i16 * 2,
                    y: floor + p[1] as i16 * 2,
                    z: z + CREATURE_DEPTHS[index] as i16 * 2,
                }
            });
            triangle(sink, points, palette[face[3] as usize], camera_y);
        }
    }
    for bird in 0..3i16 {
        let x = -4700 + elapsed as i16 * 24 + bird * 180;
        let y = 1050 + bird * 110;
        let z = 2800 + bird * 160;
        let flap = crate::math::sin8(
            (elapsed as u8)
                .wrapping_mul(5)
                .wrapping_add(bird as u8 * 53),
        ) / 4;
        // Birds are camera-facing silhouettes. Flapping changes the outline,
        // not the plane, so a wing never turns into an accidental back face.
        let body = Vec3 { x, y, z };
        let head = Vec3 {
            x: x + 12,
            y: y + 15,
            z,
        };
        triangle(
            sink,
            [
                head,
                body,
                Vec3 {
                    x: x - 95,
                    y: y + flap,
                    z,
                },
            ],
            0,
            camera_y,
        );
        triangle(
            sink,
            [
                body,
                head,
                Vec3 {
                    x: x + 95,
                    y: y + flap,
                    z,
                },
            ],
            0,
            camera_y,
        );
    }
}

#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.transport.data")]
static TRANSPORT_POINTS: [[i8; 2]; 20] = [
    [-100, 0],
    [-72, 28],
    [58, 28],
    [92, 8],
    [92, -8],
    [66, -20],
    [-72, -20],
    [-32, 0],
    [64, 7],
    [-55, 28],
    [-40, 50],
    [36, 50],
    [48, 28],
    [-72, 18],
    [-58, 18],
    [-64, 8],
    [-26, 12],
    [44, 12],
    [44, 0],
    [-26, 0],
];
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.transport.data")]
static TRANSPORT_FACES: [[u8; 4]; 14] = [
    [0, 1, 7, 12],
    [1, 2, 7, 15],
    [2, 8, 7, 12],
    [2, 3, 8, 15],
    [3, 4, 8, 11],
    [8, 4, 5, 11],
    [7, 8, 5, 9],
    [0, 7, 6, 11],
    [7, 5, 6, 11],
    [9, 10, 11, 12],
    [9, 11, 12, 15],
    [13, 14, 15, 14],
    [16, 17, 18, 7],
    [16, 18, 19, 7],
];

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.transport")]
fn transport(sink: &mut SceneSink<'_>, elapsed: u16, camera_y: i16) {
    // At both boundaries the entire craft (including its broad hull) is beyond
    // the viewport. The camera passes beneath it during the central four seconds.
    if !(50..350).contains(&elapsed) {
        return;
    }
    let x = 4800 - elapsed as i16 * 24;
    let y = 700 + crate::math::sin8((elapsed as u8).wrapping_mul(2)) / 8;
    for face in TRANSPORT_FACES {
        let points = core::array::from_fn(|corner| {
            let p = TRANSPORT_POINTS[face[corner] as usize];
            Vec3 {
                x: x + p[0] as i16 * 8,
                y: y + p[1] as i16 * 8,
                z: 2000,
            }
        });
        triangle(sink, points, face[3], camera_y);
    }
    let pulse = 144 + crate::math::sin8((elapsed as u8).wrapping_mul(7)) / 4;
    for pod in [-480, 440] {
        let x = x + pod;
        let y = y - 210;
        // Three faceted engine faces and two tapered exhaust triangles per pod.
        strip(
            sink,
            [x - 120, x - 85],
            [y + 90, y - 35],
            [x + 120, x + 85],
            [y + 90, y - 35],
            [1980, 1980],
            [12, 11],
            camera_y,
            0,
        );
        triangle(
            sink,
            [
                Vec3 {
                    x: x - 85,
                    y: y - 35,
                    z: 1978,
                },
                Vec3 {
                    x: x + 85,
                    y: y - 35,
                    z: 1978,
                },
                Vec3 {
                    x,
                    y: y - 65,
                    z: 1978,
                },
            ],
            7,
            camera_y,
        );
        triangle(
            sink,
            [
                Vec3 {
                    x: x - 65,
                    y: y - 45,
                    z: 1982,
                },
                Vec3 {
                    x: x + 65,
                    y: y - 45,
                    z: 1982,
                },
                Vec3 {
                    x: x + 55,
                    y: y - pulse,
                    z: 1982,
                },
            ],
            10,
            camera_y,
        );
        triangle(
            sink,
            [
                Vec3 {
                    x: x - 30,
                    y: y - 45,
                    z: 1976,
                },
                Vec3 {
                    x: x + 30,
                    y: y - 45,
                    z: 1976,
                },
                Vec3 {
                    x: x + 25,
                    // The inner flame tapers below its root even at the
                    // smallest pulse; it must not fold through that edge.
                    y: y - (pulse / 2).max(46),
                    z: 1976,
                },
            ],
            1,
            camera_y,
        );
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "mos", link_section = ".phase.scenery.meteors")]
fn meteors(sink: &mut SceneSink<'_>, elapsed: u16) {
    for (index, start) in crate::transition::METEOR_STARTS.iter().enumerate() {
        let age = elapsed.wrapping_sub(*start);
        if age == 0 || age >= crate::transition::METEOR_DURATION {
            continue;
        }
        // Alternating left/right lanes also identify the two sound channels.
        let origin = if index & 1 == 0 {
            -600 + (index as i16 / 2) * 200
        } else {
            2200 - (index as i16 / 2) * 240
        };
        let x = origin - age as i16 * 12;
        let y = 1550 + (index as i16 % 3) * 90 - age as i16 * 12;
        let remaining = crate::transition::METEOR_DURATION - age;
        let width = age.min(remaining).min(8) as i16 * 5;
        let tail = if age < 24 {
            age as i16 * 28
        } else if remaining < 16 {
            remaining as i16 * 42
        } else {
            672
        };
        // These are camera-independent sky coordinates. A depth beyond the
        // horizon lets its silhouettes occlude streaks; no STATIC_SKY flags are
        // used because each head and its tapered trail move every frame.
        let a = Vec3 {
            x: x - width,
            y: y + width,
            z: 2600,
        };
        let b = Vec3 {
            x: x + width,
            y: y - width,
            z: 2600,
        };
        let tip = Vec3 {
            x: x + tail,
            y: y + tail,
            z: 2600,
        };
        sink.triangle(a, tip, b, 10, 0);
        sink.triangle(a, tip, Vec3 { x, y, z: 2600 }, 7, 0);
        sink.triangle(
            a,
            b,
            Vec3 {
                x: x - width,
                y: y - width,
                z: 2600,
            },
            if remaining < 8 { 7 } else { 1 },
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::assets::STAGE_INFOS;
    use std::vec::Vec;
    const BRIDGES: [u16; 11] = [
        3750, 7900, 12050, 16200, 20350, 24500, 28650, 32800, 36950, 41100, 45250,
    ];

    #[test]
    fn byte_height_arithmetic_preserves_all_signed_profiles() {
        let scales = [32, 16, 16, 16, 48, 48, 24, 32, 40, 48, 22, 24];
        for style in 0..crate::assets::FIRST_ORBITAL_THEME {
            for row in [0u16, 1, 7, 15, 16, 1023, 65528, 65535] {
                for side in [false, true] {
                    let phase = row.wrapping_add(if side { 7 } else { 0 }) & 15;
                    let expected = HEIGHT_BASE[style as usize]
                        + PROFILE[phase as usize] as i16 * scales[style as usize];
                    assert_eq!(terrain_height(row, side, style), expected);
                }
            }
            for row in 0..16 {
                let expected = HEIGHT_BASE[style as usize]
                    + PROFILE[row as usize] as i16 * scales[style as usize];
                assert_eq!(terrain_height(row, false, style), expected);
            }
        }
    }

    #[test]
    fn compact_backdrop_addresses_match_every_authored_face() {
        for theme in 0..TERRESTRIAL_THEMES {
            for face in 0..14usize {
                // Frozen safe indexing oracle, independent of the compact
                // byte offsets used by the native table decoder.
                let expected = if face < 5 {
                    (
                        core::array::from_fn(|corner| {
                            let xy = HORIZONS[theme][face * 3 + corner];
                            Vec3 {
                                x: xy[0] as i16 * 32,
                                y: xy[1] as i16 * 16 - BACKDROP_CAMERA_Y,
                                z: 2350,
                            }
                        }),
                        HORIZON_COLORS[theme][face & 1],
                    )
                } else {
                    let cloud = (face - 5) / 3;
                    let facet = (face - 5) % 3;
                    let center = CLOUD_CENTERS[theme][cloud];
                    let vertices = [0, facet + 1, facet + 2];
                    (
                        core::array::from_fn(|corner| {
                            let xy = CLOUD_OUTLINES[theme][vertices[corner]];
                            Vec3 {
                                x: (center[0] as i16 + xy[0] as i16) * 32,
                                y: (center[1] as i16 + xy[1] as i16) * 16,
                                z: center[2] as i16 * 32,
                            }
                        }),
                        CLOUD_COLORS[theme][(facet == 2) as usize],
                    )
                };
                assert_eq!(backdrop_face(theme as u8, face as u8), expected);
            }
        }
    }

    #[test]
    #[should_panic]
    fn compact_backdrop_rejects_invalid_theme_before_table_reads() {
        backdrop_face(crate::assets::FIRST_ORBITAL_THEME, 0);
    }

    #[test]
    #[should_panic]
    fn compact_backdrop_rejects_invalid_face_before_table_reads() {
        backdrop_face(9, 14);
    }

    fn context(stage: u8, elapsed: u16, camera_y: i16) -> Decoration {
        Decoration {
            scene_ticks: 3750 + elapsed,
            fraction: 0,
            elapsed,
            camera_y,
            stage,
            info: STAGE_INFOS[stage as usize],
            ground_color: GROUND_COLORS[STAGE_INFOS[stage as usize].theme as usize],
            legacy: false,
        }
    }

    #[derive(Default, Debug, PartialEq, Eq)]
    struct Capture(Vec<([Vec3; 3], u8, u8)>);
    impl GeometrySink for Capture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.0.push(([a, b, c], color, flags));
        }
    }

    #[derive(Default)]
    struct ShadowCapture {
        geometry: Capture,
        casters: Vec<crate::shadow::Caster>,
        enabled: bool,
    }
    impl GeometrySink for ShadowCapture {
        fn triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, color: u8, flags: u8) {
            self.geometry.triangle(a, b, c, color, flags);
        }
        fn shadow_enabled(&self) -> bool {
            self.enabled
        }
        fn shadow_caster(&mut self, caster: crate::shadow::Caster) {
            self.casters.push(caster);
        }
    }

    fn shadow_scene(
        stage: u8,
        elapsed: u16,
        crossing: bool,
        camera: i16,
        enabled: bool,
    ) -> ShadowCapture {
        let info = STAGE_INFOS[stage as usize];
        let mut bytes = [0; crate::assets::SEGMENT_CACHE_SIZE];
        bytes[..4].copy_from_slice(b"SMS2");
        bytes[4] = stage;
        bytes[5] = info.enemy_profile;
        bytes[6] = if info.theme < crate::assets::FIRST_ORBITAL_THEME {
            GROUND_COLORS[info.theme as usize]
        } else {
            0
        };
        bytes[8..16].copy_from_slice(&[
            info.enemy_profile,
            info.music_cue,
            info.bridge_profile,
            info.boss_kind,
            info.theme,
            info.next_theme,
            info.previous_theme,
            0,
        ]);
        let segment = Segment::new(&bytes).unwrap();
        let mut result = ShadowCapture {
            enabled,
            ..ShadowCapture::default()
        };
        emit(
            &mut result,
            &segment,
            3750 + elapsed,
            0,
            stage,
            crossing.then_some((stage, elapsed)),
            camera,
            false,
        );
        result
    }

    #[test]
    fn scenery_shadow_casters_stay_bounded_through_every_crossing() {
        for stage in 0..18 {
            for elapsed in 0..400 {
                for crossing in [false, true] {
                    if crossing && stage == 17 {
                        continue;
                    }
                    let scene = shadow_scene(stage, elapsed, crossing, 40, true);
                    if stage < 11 {
                        assert!(
                            scene.casters.is_empty(),
                            "background animation shadow: stage {stage}, tick {elapsed}"
                        );
                    }
                    assert!(
                        scene.casters.len() <= 16,
                        "casters: stage {stage}, tick {elapsed}"
                    );
                    for caster in &scene.casters {
                        assert!(caster.half_x > 0 && caster.half_z > 0);
                        assert!((1..=4).contains(&(caster.shape & 15)));
                        assert_eq!(caster.shape & 0xc0, 0);
                    }
                }
            }
        }
    }

    #[test]
    fn disabling_decorative_shadows_preserves_every_scenery_triangle() {
        for stage in 0..18 {
            for elapsed in [0, 100, 150, 199, 200, 250, 399] {
                for crossing in [false, true] {
                    let enabled = shadow_scene(stage, elapsed, crossing, 40, true);
                    let disabled = shadow_scene(stage, elapsed, crossing, 40, false);
                    assert_eq!(enabled.geometry, disabled.geometry);
                    assert!(disabled.casters.is_empty());
                }
            }
        }
    }

    #[test]
    fn space_carrier_side_hulls_remain_visible_without_decorative_casters() {
        for camera in [-65, 0, 65] {
            // Two 128-tick rows cover the complete scroll cycle and both side parities.
            for elapsed in 0..256 {
                let enabled = shadow_scene(16, elapsed, false, camera, true);
                let disabled = shadow_scene(16, elapsed, false, camera, false);
                assert!(
                    enabled.casters.is_empty(),
                    "parked hull shadow: tick {elapsed}, camera {camera}"
                );
                assert_eq!(enabled.geometry, disabled.geometry);
                let hull_faces = enabled
                    .geometry
                    .0
                    .iter()
                    .filter(|face| face.2 & (STATIC_SKY | crate::EXTERIOR_TERRAIN) == 0)
                    .count();
                assert!(
                    matches!(hull_faces, 24 | 36),
                    "two or three parked hulls must remain: tick {elapsed}, camera {camera}"
                );
            }
        }
    }

    #[test]
    fn decorative_casters_follow_geometry_camera_offsets_exactly_once() {
        for stage in [12, 13, 14, 15] {
            let a = shadow_scene(stage, 150, false, 24, true);
            let b = shadow_scene(stage, 150, false, 56, true);
            assert_eq!(a.casters.len(), b.casters.len());
            assert!(!a.casters.is_empty());
            for (a, b) in a.casters.iter().zip(&b.casters) {
                assert_eq!(a.center.x, b.center.x);
                assert_eq!(a.center.z, b.center.z);
                assert_eq!(a.center.y - b.center.y, 32);
                assert_eq!((a.half_x, a.half_z, a.shape), (b.half_x, b.half_z, b.shape));
            }
        }
    }

    fn normal(points: [Vec3; 3]) -> [i64; 3] {
        let a = [
            i64::from(points[1].x) - i64::from(points[0].x),
            i64::from(points[1].y) - i64::from(points[0].y),
            i64::from(points[1].z) - i64::from(points[0].z),
        ];
        let b = [
            i64::from(points[2].x) - i64::from(points[0].x),
            i64::from(points[2].y) - i64::from(points[0].y),
            i64::from(points[2].z) - i64::from(points[0].z),
        ];
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    #[test]
    fn backdrops_keep_camera_facing_winding_through_every_transition() {
        for info in &STAGE_INFOS[..11] {
            for elapsed in 0..400 {
                let mut scene = Capture::default();
                backdrop(&mut scene, info, elapsed, 0);
                for (face, (points, _, _)) in scene.0.into_iter().enumerate() {
                    assert!(
                        normal(points)[2] < 0,
                        "backdrop {} -> {} face {face}, tick {elapsed}",
                        info.theme,
                        info.next_theme
                    );
                }
            }
        }
    }

    #[test]
    fn cloud_and_crystal_fans_keep_connected_outlines_during_every_crossing() {
        use std::collections::BTreeSet;

        // Reordering crystal vertices must retain its original five corners.
        assert_eq!(
            BTreeSet::from(CLOUD_OUTLINES[4]),
            BTreeSet::from([[-16, 0], [-11, -48], [0, -68], [8, -38], [18, 0]])
        );
        for stage in 0..11 {
            for elapsed in 0..400 {
                let mut scene = Capture::default();
                land(&mut scene, &context(stage, elapsed, 40), 0);
                let backdrop = &scene.0[scene.0.len() - 14..];
                for fan in backdrop[5..].chunks_exact(3) {
                    for pair in fan.windows(2) {
                        let a = pair[0].0;
                        let b = pair[1].0;
                        assert_eq!(a[0], b[0], "fan root, stage {stage}, tick {elapsed}");
                        assert_eq!(a[2], b[1], "fan edge, stage {stage}, tick {elapsed}");
                        assert_eq!(
                            a.iter().filter(|point| b.contains(point)).count(),
                            2,
                            "exact shared edge, stage {stage}, tick {elapsed}"
                        );
                    }
                    for (points, _, _) in fan {
                        assert!(
                            normal(*points)[2] < 0,
                            "fan must face camera, stage {stage}, tick {elapsed}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn terrain_is_authored_upward_and_billboards_toward_the_camera() {
        for section in 0..12u8 {
            for phase in 0..64 {
                for legacy in [false, true] {
                    let mut context = context(section, 400, 40);
                    context.scene_ticks = phase;
                    context.legacy = legacy;
                    let mut scene = Capture::default();
                    land(&mut scene, &context, 0);
                    for (points, _, flags) in scene.0 {
                        if flags & EXTERIOR_TERRAIN != 0 {
                            let n = normal(points);
                            assert!(
                                n[1] > 0 || n == [0; 3],
                                "section {section}, phase {phase}: {points:?}, normal {n:?}"
                            );
                        }
                    }
                }
            }
        }
        for profile in 0..3 {
            for elapsed in 0..400 {
                for (points, _, flags) in decoration(profile, elapsed, 40).0 {
                    assert_eq!(flags, 0);
                    assert!(
                        normal(points)[2] < 0,
                        "artwork profile {profile}, tick {elapsed}"
                    );
                }
            }
        }
    }

    #[test]
    fn sign_selected_sides_match_original_coordinates_across_every_stage_and_seam() {
        for (stage, info) in STAGE_INFOS[..12].iter().enumerate() {
            let start = stage as u16 * 4150;
            for row in start.saturating_sub(400) / 64..=(start + 4350) / 64 {
                for legacy in [false, true] {
                    let first = row_at(row, start, info, legacy);
                    let last = row_at(row + 1, start, info, legacy);
                    for side in [-1i16, 1] {
                        let mut actual = Capture::default();
                        let mut expected = Capture::default();
                        emit_side(&mut actual, &first, &last, side > 0, [320, 832], [3, 7], 37);
                        let heights = if side < 0 {
                            [first.left, last.left]
                        } else {
                            [first.right, last.right]
                        };
                        let edges = [side * first.edge, side * last.edge];
                        strip(
                            &mut expected,
                            [side * first.lane, side * last.lane],
                            [-105; 2],
                            edges,
                            heights,
                            [320, 832],
                            [3, 7],
                            37,
                            EXTERIOR_TERRAIN,
                        );
                        if first.edge < 640 || last.edge < 640 {
                            strip(
                                &mut expected,
                                edges,
                                heights,
                                [side * 640; 2],
                                heights,
                                [320, 832],
                                [3, 7],
                                37,
                                EXTERIOR_TERRAIN,
                            );
                        } else if matches!(first.style, 2 | 6 | 7) && first.style == last.style {
                            strip(
                                &mut expected,
                                [side * 95; 2],
                                [-103; 2],
                                [side * 100; 2],
                                [-103; 2],
                                [320, 832],
                                [15; 2],
                                37,
                                EXTERIOR_TERRAIN,
                            );
                        }
                        assert_eq!(actual, expected, "stage {stage}, row {row}, side {side}");
                    }
                }
            }
        }
    }

    fn capture(ticks: u16, section: u8, transition: Option<(u8, u16)>, camera: i16) -> Capture {
        let mut bytes = [0; crate::assets::SEGMENT_CACHE_SIZE];
        bytes[..4].copy_from_slice(b"SMS2");
        bytes[4] = section;
        let info = STAGE_INFOS[section as usize];
        bytes[5] = info.enemy_profile;
        bytes[6] = GROUND_COLORS[info.theme as usize];
        bytes[8..16].copy_from_slice(&[
            info.enemy_profile,
            info.music_cue,
            info.bridge_profile,
            info.boss_kind,
            info.theme,
            info.next_theme,
            info.previous_theme,
            0,
        ]);
        let segment = Segment::new(&bytes).unwrap();
        let mut result = Capture::default();
        emit(
            &mut result,
            &segment,
            ticks - section as u16 * 4150,
            0,
            section,
            transition,
            camera,
            false,
        );
        result
    }

    #[test]
    fn all_bridge_ticks_fit_scenery_and_projected_command_reservations() {
        for (section, start) in BRIDGES.into_iter().enumerate() {
            for elapsed in 0..400 {
                let transition = Some((section as u8, elapsed));
                for camera in [24, 40, 56] {
                    let scene = capture(start + elapsed, section as u8, transition, camera);
                    assert!(
                        scene.0.len() <= raw_face_limit(transition) as usize,
                        "bridge {section} tick {elapsed}: {}",
                        scene.0.len()
                    );
                    let mut renderer = crate::render::Renderer::new();
                    renderer.begin(sky_color(
                        STAGE_INFOS[section].theme,
                        Some((STAGE_INFOS[section].next_theme, elapsed)),
                    ));
                    for &(points, color, flags) in &scene.0 {
                        assert!(color < 16);
                        renderer.triangle(points[0], points[1], points[2], color, flags);
                    }
                    assert_eq!(renderer.dropped, 0);
                    // Scenery stays within the existing staging reservation;
                    // foreground capacity is computed after projection.
                    assert!(renderer.triangle_count <= 96);
                }
            }
        }
    }

    #[test]
    fn spatial_bridge_samples_have_identical_shared_edges_and_move_only_with_world() {
        for (section, start) in BRIDGES.into_iter().enumerate() {
            for tick in start - 256..start + 657 {
                let row = tick >> 6;
                let amount = tick & 63;
                let first = row_at(row, section as u16 * 4150, &STAGE_INFOS[section], false);
                let shared = row_at(row + 1, section as u16 * 4150, &STAGE_INFOS[section], false);
                // Replacing the front row keeps the old far edge exactly.
                if amount == 63 {
                    assert_eq!(
                        shared,
                        row_at(
                            (tick + 1) >> 6,
                            section as u16 * 4150,
                            &STAGE_INFOS[section],
                            false
                        )
                    );
                }
                for sample in [first, shared] {
                    assert!((190..=640).contains(&sample.edge));
                    assert!((-105..=160).contains(&sample.left));
                    assert!((-105..=160).contains(&sample.right));
                }
            }
        }
        // All vertices shared by a shoulder and its outer cap coincide, even
        // while the two ends of a band have different shoulder widths/heights.
        for (section, start) in BRIDGES.into_iter().enumerate() {
            for elapsed in [0, 1, 63, 100, 199, 255, 300, 399] {
                let scene = capture(
                    start + elapsed,
                    section as u8,
                    Some((section as u8, elapsed)),
                    40,
                );
                let terrain_count = capture(start + elapsed, section as u8, None, 40).0.len() - 14;
                let terrain = &scene.0[..terrain_count];
                for pair in terrain.chunks_exact(2) {
                    assert_eq!(pair[0].0[0], pair[1].0[0]);
                    assert!(
                        pair[1].0[1..].contains(&pair[0].0[1])
                            || pair[1].0[1..].contains(&pair[0].0[2])
                    );
                }
            }
        }
    }

    #[test]
    fn transition_endpoints_match_backdrops_and_sky_of_adjacent_levels() {
        for (section, start) in BRIDGES.into_iter().enumerate() {
            for elapsed in [0, 399] {
                let expected_theme = STAGE_INFOS[section + (elapsed != 0) as usize].theme;
                let scene = capture(
                    start + elapsed,
                    section as u8,
                    Some((section as u8, elapsed)),
                    40,
                );
                let terrain_count = capture(start + elapsed, section as u8, None, 40).0.len() - 14;
                for (face, actual) in scene.0[terrain_count..terrain_count + 14]
                    .iter()
                    .enumerate()
                {
                    let (points, color) = backdrop_face(expected_theme, face as u8);
                    assert_eq!((actual.0, actual.1), (points, color));
                }
                assert_eq!(
                    sky_color(
                        STAGE_INFOS[section].theme,
                        Some((STAGE_INFOS[section].next_theme, elapsed))
                    ),
                    SKY_COLORS[expected_theme as usize]
                );
            }
            // Progress is in the terrain sampler's absolute clock, so a mode
            // handoff cannot change the terrain beneath an identical camera.
            let before = capture(start, section as u8, None, 40);
            let entry = capture(start, section as u8, Some((section as u8, 0)), 40);
            let terrain_count = before.0.len() - 14;
            assert_eq!(&before.0[..terrain_count], &entry.0[..terrain_count]);
            let end = capture(start + 400, section as u8 + 1, None, 40);
            assert!(end.0.len() <= 54);
        }
    }

    #[test]
    fn wildlife_is_deterministic_animated_and_never_marked_static() {
        let mut a = Capture::default();
        let mut b = Capture::default();
        let mut c = Capture::default();
        wildlife(&mut a, &context(0, 200, 40));
        wildlife(&mut b, &context(0, 200, 40));
        wildlife(&mut c, &context(0, 208, 40));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.0.len(), 26);
        assert!(a.0.iter().all(|face| face.2 == 0));
        assert_ne!(a.0[0].0, c.0[0].0, "feet must stride");
        assert_ne!(a.0[20].0, c.0[20].0, "wings must flap");
    }

    fn decoration(profile: u8, elapsed: u16, camera: i16) -> Capture {
        let stage = [0, 2, 4][profile as usize];
        let mut result = Capture::default();
        super::decoration(&mut result, &context(stage, elapsed, camera));
        result
    }

    #[test]
    fn bridges_have_distinct_deterministic_decorations_with_reserved_capacity() {
        let wildlife = decoration(0, 200, 40);
        let transport = decoration(1, 200, 40);
        let meteors = decoration(2, 200, 40);
        assert_eq!(wildlife.0.len(), 26);
        assert_eq!(transport.0.len(), 24);
        assert_eq!(meteors.0.len(), 6);
        assert_ne!(wildlife, transport);
        assert_ne!(transport, meteors);
        for section in 0..3 {
            for elapsed in 0..400 {
                let first = decoration(section, elapsed, 40);
                assert_eq!(first, decoration(section, elapsed, 40));
                assert!(first.0.len() <= 26);
                assert!(first.0.iter().all(|face| face.2 == 0));
            }
        }
    }

    #[test]
    fn transport_crosses_right_to_left_bobs_and_pulses_then_leaves_offscreen() {
        let start = decoration(1, 50, 40);
        let end = decoration(1, 349, 40);
        assert!(start
            .0
            .iter()
            .flat_map(|face| face.0)
            .all(|p| crate::projection::project(p).0 >= 160));
        assert!(end
            .0
            .iter()
            .flat_map(|face| face.0)
            .all(|p| crate::projection::project(p).0 < 0));
        assert!(decoration(1, 49, 40).0.is_empty());
        assert!(decoration(1, 350, 40).0.is_empty());
        let a = decoration(1, 200, 40);
        let b = decoration(1, 208, 40);
        assert!(a.0[0].0[0].x > b.0[0].0[0].x);
        assert_ne!(a.0[0].0[0].y, b.0[0].0[0].y, "hull must hover");
        assert_ne!(
            a.0[17].0[2].y - a.0[17].0[0].y,
            b.0[17].0[2].y - b.0[17].0[0].y,
            "exhaust must pulse independently"
        );
    }

    #[test]
    fn meteor_shower_is_sky_fixed_above_cockpit_and_has_smooth_boundaries() {
        assert!(decoration(2, 100, 40).0.is_empty());
        assert!(decoration(2, 380, 40).0.is_empty());
        let mut peak = 0;
        for elapsed in 0..400 {
            let scene = decoration(2, elapsed, 24);
            assert_eq!(scene, decoration(2, elapsed, 56));
            peak = peak.max(scene.0.len());
            for (points, _, _) in scene.0 {
                for point in points {
                    assert_eq!(point.z, 2600, "streaks remain behind the horizon");
                    assert!(
                        crate::projection::project(point).1 < 75,
                        "keep the sky show above gameplay"
                    );
                }
            }
        }
        assert_eq!(peak, 12, "four overlapping meteors build the shower");
        let first = decoration(2, 101, 40);
        let later = decoration(2, 120, 40);
        assert!(first.0[0].0[0].x > later.0[0].0[0].x);
        assert!(first.0[0].0[0].y > later.0[0].0[0].y);
        assert!(
            first.0[0].0[1].x - first.0[0].0[0].x < later.0[0].0[1].x - later.0[0].0[0].x,
            "trail grows into view"
        );
        // The first emitted meteor is the oldest, now on its last visible tick.
        let mut ending = Capture::default();
        meteors(&mut ending, 179);
        let first_tail = ending.0[0].0;
        assert!(first_tail[1].x - first_tail[0].x < 60);
    }

    #[test]
    fn meteor_sound_onsets_match_the_visible_head_and_center_band() {
        for (index, start) in crate::transition::METEOR_STARTS.into_iter().enumerate() {
            // The sound cue begins eight ticks after each head appears. Find
            // this meteor among all older, still-visible three-face streaks.
            let elapsed = start + 8;
            let prior = crate::transition::METEOR_STARTS[..index]
                .iter()
                .filter(|&&earlier| elapsed - earlier < crate::transition::METEOR_DURATION)
                .count();
            let scene = decoration(2, elapsed, 40);
            let head = scene.0[prior * 3 + 2].0;
            let x = (head[0].x + head[1].x) / 2;
            let mut clock = crate::transition::TransitionAudio::new();
            let cues = clock.update(Some((2, elapsed)));
            assert!(cues
                .events
                .into_iter()
                .flatten()
                .any(|event| event.pan == crate::audio::spatial_pan(x, head[0].z)));
            for point in head {
                let screen_x = crate::projection::project(point).0;
                assert!(
                    (0..160).contains(&screen_x),
                    "meteor {index} must be visible at sound onset"
                );
                assert_eq!(
                    screen_x < 80,
                    index & 1 == 0,
                    "meteor {index} head must match its left/right sound channel"
                );
            }
        }
    }

    #[test]
    fn visible_wildlife_and_transport_cues_follow_the_rendered_source() {
        use crate::{audio::Effect, transition::TransitionAudio};
        // Recover source centers from the actual emitted geometry, so changes
        // to the artwork's motion cannot leave independent sound paths stale.
        for (profile, tick, effect, bird) in [
            (0, 117, Effect::BirdCall, 0),
            (0, 173, Effect::BirdCall, 1),
            (0, 229, Effect::BirdCall, 2),
            (0, 130, Effect::Footstep, 0),
            (0, 208, Effect::Footstep, 0),
            (1, 185, Effect::Transport, 0),
            (1, 200, Effect::TransportAway, 0),
            (1, 212, Effect::TransportAway, 0),
        ] {
            let geometry = decoration(profile, tick, 40);
            let (x, z) = match effect {
                Effect::BirdCall => {
                    let body = geometry.0[20 + bird * 2].0[1];
                    (body.x, body.z)
                }
                Effect::Footstep => {
                    let first = geometry.0[8].0[0];
                    (
                        first.x - CREATURE_POINTS[0][0] as i16 * 2,
                        first.z - CREATURE_DEPTHS[0] as i16 * 2,
                    )
                }
                _ => {
                    let first = geometry.0[0].0[0];
                    (
                        first.x - TRANSPORT_POINTS[TRANSPORT_FACES[0][0] as usize][0] as i16 * 8,
                        first.z,
                    )
                }
            };
            let mut clock = TransitionAudio::new();
            let events: Vec<_> = clock
                .update(Some((profile, tick)))
                .events
                .into_iter()
                .flatten()
                .collect();
            assert_eq!(events.len(), 1, "profile {profile}, tick {tick}");
            assert_eq!(events[0].effect, effect);
            assert_eq!(
                events[0].pan,
                crate::audio::spatial_pan(x, z),
                "profile {profile}, tick {tick}, source ({x},{z})"
            );
        }
    }

    #[test]
    fn coast_opens_continuously_into_a_wide_water_lane_without_changing_legacy_previews() {
        let stage = 9;
        let start = BRIDGES[stage];
        let info = STAGE_INFOS[stage];
        let mut previous = 145;
        for row in (start >> 6)..=((start + 464) >> 6) {
            let sample = row_at(row, stage as u16 * 4150, &info, false);
            assert!(sample.lane >= previous);
            assert!((145..=320).contains(&sample.lane));
            previous = sample.lane;
        }
        assert_eq!(previous, 320);
        for row in ((start + 464) >> 6)..((start + 3000) >> 6) {
            assert_eq!(row_at(row, 10 * 4150, &STAGE_INFOS[10], false).lane, 320);
            assert_eq!(row_at(row, 10 * 4150, &STAGE_INFOS[10], true).lane, 145);
        }
    }

    #[test]
    fn bridge_terrain_retains_exact_world_faces_through_scroll_and_row_replacement() {
        for (section, start) in BRIDGES.into_iter().enumerate() {
            for tick in start - 128..start + 529 {
                let before = capture(tick, section as u8, None, 40);
                let after = capture(tick + 1, section as u8, None, 40);
                let after_terrain = &after.0[..after.0.len() - 14];
                for &(mut points, color, flags) in &before.0[..before.0.len() - 14] {
                    for point in &mut points {
                        point.z -= 8;
                    }
                    // Only a complete old near row is retired at a 64-tick
                    // boundary. All surviving world faces must remain exact.
                    if points.iter().map(|point| point.z).max().unwrap() > 40 {
                        assert!(
                            after_terrain.contains(&(points, color, flags)),
                            "world face changed at tick {tick}: {points:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn checked_metadata_handoff_keeps_surviving_world_faces_identical() {
        for (stage, start) in BRIDGES.into_iter().enumerate() {
            let old = capture(start + 399, stage as u8, None, 40);
            let new = capture(start + 400, stage as u8 + 1, None, 40);
            for &(mut points, color, flags) in &old.0[..old.0.len() - 14] {
                for point in &mut points {
                    point.z -= 8;
                }
                if points.iter().map(|point| point.z).max().unwrap() > 40 {
                    assert!(
                        new.0.contains(&(points, color, flags)),
                        "stage handoff {stage}"
                    );
                }
            }
        }
    }

    #[test]
    fn every_terrestrial_theme_has_a_distinct_fixed_backdrop_and_fits_ordinary_geometry() {
        let mut backgrounds = Vec::new();
        for theme in 0..crate::assets::FIRST_ORBITAL_THEME {
            let background: Vec<_> = (0..14).map(|face| backdrop_face(theme, face)).collect();
            assert!(
                !backgrounds.contains(&background),
                "duplicate theme {theme}"
            );
            backgrounds.push(background);
        }
        for stage in 0..12 {
            for phase in 0..64 {
                let capture = capture(stage * 4150 + 1000 + phase, stage as u8, None, 40);
                assert!(capture.0.len() <= 54, "stage {stage}, phase {phase}");
                assert!(capture.0.iter().all(|face| face.1 < 16));
            }
        }
    }

    #[test]
    fn rebased_clocks_preserve_terrestrial_rows_shades_and_scroll() {
        for section in 0..12u8 {
            let info = STAGE_INFOS[section as usize];
            for legacy in [false, true] {
                let old_start = section as u16 * if legacy { 3750 } else { 4150 };
                let new_start = stage_origin(section, legacy);
                for local in 0..4150 {
                    let old = old_start + local;
                    let new = new_start + local;
                    assert_eq!(old & 1023, new & 1023);
                    assert_eq!(old & 63, new & 63);
                    for ahead in 0..5 {
                        assert_eq!(
                            row_at((old >> 6) + ahead, old_start, &info, legacy),
                            row_at((new >> 6) + ahead, new_start, &info, legacy),
                            "stage {section}, tick {local}, legacy {legacy}",
                        );
                    }
                }
            }
        }
    }

    fn orbital_capture(section: u8, local: u16, elapsed: Option<u16>, camera: i16) -> Capture {
        let mut result = Capture::default();
        let context = Decoration {
            scene_ticks: local,
            fraction: 0,
            elapsed: elapsed.unwrap_or(400),
            camera_y: camera,
            stage: section,
            info: STAGE_INFOS[section as usize],
            ground_color: 0,
            legacy: false,
        };
        super::decoration(&mut result, &context);
        result
    }

    fn pixels(capture: &Capture) -> Vec<u8> {
        let mut renderer = crate::render::Renderer::new();
        renderer.begin(0);
        for &(p, color, flags) in &capture.0 {
            renderer.triangle(p[0], p[1], p[2], color, flags);
        }
        renderer.finish();
        assert_eq!(renderer.dropped, 0);
        let mut result = Vec::new();
        let mut band = [0; 1280];
        for row in 0..25 {
            renderer.render_band(row, &mut band);
            result.extend_from_slice(&band);
        }
        result
    }

    #[test]
    fn carrier_hulls_continue_past_the_camera_without_row_wrap_disappearance() {
        for camera in [24, 40, 56] {
            for tick in (0..256u16).chain(core::iter::once(u16::MAX)) {
                let before = orbital_capture(16, tick, None, camera);
                let after = orbital_capture(16, tick.wrapping_add(1), None, camera);
                let hull_start = before
                    .0
                    .iter()
                    .position(|f| f.1 == 15 && f.2 & crate::game::STATIC_SKY == 0)
                    .unwrap();
                for &(points, color, flags) in &before.0[hull_start..] {
                    let next = points.map(|p| Vec3 { z: p.z - 8, ..p });
                    if next.iter().any(|p| p.z >= crate::render::NEAR) {
                        assert!(
                            after.0.contains(&(next, color, flags)),
                            "visible carrier hull vanished at tick {tick}, camera {camera}"
                        );
                    }
                }
            }
        }
    }

    fn graveyard_wrecks(scene: &Capture) -> Vec<Capture> {
        // The wrecks flank the flight corridor; stars and the distant upper
        // rock lie outside this volume. Group connected faces by shared
        // coordinates, without depending on emission order or triangle count.
        let mut remaining: Vec<_> = scene
            .0
            .iter()
            .copied()
            .filter(|(points, _, _)| {
                points
                    .iter()
                    .all(|p| p.x.abs() <= 750 && (-200..300).contains(&p.y))
            })
            .collect();
        let mut wrecks = Vec::new();
        while let Some(seed) = remaining.pop() {
            let mut wreck = Capture(Vec::from([seed]));
            loop {
                let linked = remaining.iter().position(|(points, _, _)| {
                    wreck
                        .0
                        .iter()
                        .any(|(existing, _, _)| points.iter().any(|p| existing.contains(p)))
                });
                let Some(index) = linked else { break };
                wreck.0.push(remaining.swap_remove(index));
            }
            wrecks.push(wreck);
        }
        assert!(!wrecks.is_empty(), "graveyard must contain visible wrecks");
        wrecks
    }

    #[test]
    fn graveyard_bodies_are_closed_and_use_visible_painted_facets() {
        use std::collections::{BTreeMap, BTreeSet};
        for camera in [24, 40, 56] {
            for tick in [0, 127, 128, 255, u16::MAX] {
                for wreck in graveyard_wrecks(&orbital_capture(14, tick, None, camera)) {
                    let highest = wreck
                        .0
                        .iter()
                        .flat_map(|f| &f.0)
                        .map(|p| p.y)
                        .max()
                        .unwrap();
                    let mut edges = BTreeMap::new();
                    let mut vertices = BTreeSet::new();
                    let mut body_faces = 0;
                    let mut fins = 0;
                    let mut signed_volume = 0i64;
                    for (points, color, flags) in wreck.0 {
                        assert!(matches!(color, 8 | 12 | 14 | 15), "wreck ink must stay visible");
                        assert_eq!(flags, 0);
                        if points.iter().any(|p| p.y == highest) {
                            fins += 1;
                            assert_eq!(color, 15, "attached fin is a light-gray accent");
                            continue;
                        }
                        body_faces += 1;
                        let p = points.map(|p| [p.x, p.y, p.z]);
                        vertices.extend(p);
                        let wide = p.map(|p| p.map(i64::from));
                        signed_volume += wide[0][0]
                            * (wide[1][1] * wide[2][2] - wide[1][2] * wide[2][1])
                            + wide[0][1] * (wide[1][2] * wide[2][0] - wide[1][0] * wide[2][2])
                            + wide[0][2] * (wide[1][0] * wide[2][1] - wide[1][1] * wide[2][0]);
                        let a = core::array::from_fn::<_, 3, _>(|i| i32::from(p[1][i] - p[0][i]));
                        let b = core::array::from_fn::<_, 3, _>(|i| i32::from(p[2][i] - p[0][i]));
                        assert_ne!(
                            [
                                a[1] * b[2] - a[2] * b[1],
                                a[2] * b[0] - a[0] * b[2],
                                a[0] * b[1] - a[1] * b[0]
                            ],
                            [0; 3],
                            "body facets must have area"
                        );
                        for (from, to) in [(p[0], p[1]), (p[1], p[2]), (p[2], p[0])] {
                            let edge = edges.entry((from.min(to), from.max(to))).or_insert((0, 0));
                            edge.0 += 1;
                            edge.1 += if from < to { 1 } else { -1 };
                        }
                    }
                    assert_eq!(fins, 2, "the attached fin has an explicit front and back");
                    assert!(signed_volume > 0, "closed wreck faces must point outward");
                    assert!(
                        edges.values().all(|&edge| edge == (2, 0)),
                        "body must have no missing faces or inconsistent shared edges"
                    );
                    assert_eq!(
                        vertices.len() + body_faces,
                        edges.len() + 2,
                        "connected body must form a closed shell"
                    );
                }
            }
        }
    }

    #[test]
    fn both_graveyard_inward_sides_have_visible_projected_fill_at_every_camera_height() {
        for camera in [24, 40, 56] {
            let mut checked_sides = [false; 2];
            for tick in [0, 128] {
                for wreck in graveyard_wrecks(&orbital_capture(14, tick, None, camera)) {
                    let bow = *wreck
                        .0
                        .iter()
                        .flat_map(|f| &f.0)
                        .min_by_key(|p| p.z)
                        .unwrap();
                    if !(256..1500).contains(&bow.z) {
                        continue;
                    }
                    let left = bow.x < 0;
                    let inward = Capture(
                        wreck
                            .0
                            .iter()
                            .copied()
                            .filter(|(points, color, _)| {
                                *color == 12
                                    && points.iter().all(|p| {
                                        if left {
                                            p.x >= bow.x
                                        } else {
                                            p.x <= bow.x
                                        }
                                    })
                            })
                            .collect(),
                    );
                    assert!(!inward.0.is_empty(), "missing flight-corridor-facing wall");
                    let side_pixels = pixels(&inward);
                    let covered = side_pixels.iter().filter(|&&p| p == 12).count();
                    let complete = pixels(&wreck);
                    let visible = side_pixels
                        .iter()
                        .zip(complete)
                        .filter(|(side, actual)| **side == 12 && *actual == 12)
                        .count();
                    assert!(
                        covered >= 12,
                        "inward wall must project to a substantial surface"
                    );
                    assert!(
                        visible >= covered / 2,
                        "inward wall is obscured or missing at camera {camera}, left={left}"
                    );
                    checked_sides[usize::from(left)] = true;
                }
            }
            assert_eq!(checked_sides, [true; 2]);
        }
    }

    #[test]
    fn graveyard_wrecks_move_continuously_until_every_facet_passes_the_camera() {
        for camera in [24, 40, 56] {
            for tick in (0..256u16).chain(core::iter::once(u16::MAX)) {
                let before = orbital_capture(14, tick, None, camera);
                let after = orbital_capture(14, tick.wrapping_add(1), None, camera);
                for wreck in graveyard_wrecks(&before) {
                    for (points, color, flags) in wreck.0 {
                        let next = points.map(|p| Vec3 { z: p.z - 8, ..p });
                        if next.iter().any(|p| p.z >= crate::render::NEAR) {
                            assert!(
                                after.0.contains(&(next, color, flags)),
                                "visible graveyard face vanished at tick {tick}, camera {camera}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn orbital_scenes_are_distinct_black_space_with_bounded_geometry() {
        let mut samples = Vec::new();
        for section in 12..18u8 {
            assert_eq!(sky_color(STAGE_INFOS[section as usize].theme, None), 0);
            for tick in 0..256 {
                for camera in [24, 40, 56] {
                    let scene = orbital_capture(section, tick, None, camera);
                    assert!(
                        scene.0.len() <= raw_face_limit(None) as usize,
                        "stage {section}, tick {tick}"
                    );
                    let mut deck_faces = 0;
                    for (points, color, flags) in &scene.0 {
                        assert!(*color < 16);
                        if flags & EXTERIOR_TERRAIN != 0 {
                            assert_eq!(section, 16, "only the carrier has a protected deck");
                            let world_y = points[0].y + camera;
                            assert!(matches!(world_y, -105 | -103));
                            assert!(points.iter().all(|p| p.y + camera == world_y));
                            deck_faces += 1;
                        }
                    }
                    assert_eq!(deck_faces, if section == 16 { 24 } else { 0 });
                    let mut renderer = crate::render::Renderer::new();
                    renderer.begin(0);
                    for &(p, color, flags) in &scene.0 {
                        renderer.triangle(p[0], p[1], p[2], color, flags);
                    }
                    assert_eq!(renderer.dropped, 0);
                    assert!(renderer.triangle_count <= 80);
                }
            }
            let image = pixels(&orbital_capture(section, 100, None, 40));
            assert!(
                !samples.contains(&image),
                "orbital stage {section} duplicates an earlier scene"
            );
            assert!(image.iter().filter(|&&p| p == 0).count() > 8000);
            samples.push(image);
        }
    }

    #[test]
    fn orbital_midpoint_tail_swap_has_exactly_the_same_visible_starfield() {
        for section in 12..17u8 {
            for camera in [24, 40, 56] {
                let before = pixels(&orbital_capture(section, 3949, Some(199), camera));
                let after = pixels(&orbital_capture(section, 3950, Some(200), camera));
                assert_eq!(before, after, "crossing after stage {section}");
            }
            // The final tick and incoming checkpoint advance their world phase
            // by one tick; no additional local clock is reset at the handoff.
            let a = orbital_capture(section, 4149, Some(399), 40);
            let b = orbital_capture(section + 1, 65535, None, 40);
            assert_eq!(
                a.0.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(),
                b.0.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(),
            );
        }
    }

    #[test]
    fn orbital_crossings_fit_staging_with_explicit_panel_backs() {
        for section in 12..17 {
            for elapsed in 0..400 {
                for camera in [24, 40, 56] {
                    let scene = orbital_capture(section, 3750 + elapsed, Some(elapsed), camera);
                    assert!(scene.0.len() <= raw_face_limit(Some((section, elapsed))) as usize);
                    assert!(scene.0.len() <= crate::render::SCENERY_CAPACITY);
                    let mut renderer = crate::render::Renderer::new();
                    for (p, color, flags) in scene.0 {
                        renderer.triangle(p[0], p[1], p[2], color, flags);
                    }
                    assert_eq!(renderer.dropped, 0);
                    assert!(
                        renderer.triangle_count <= 96,
                        "orbital crossing {section}, tick {elapsed}, camera {camera}"
                    );
                }
            }
        }
    }

    #[test]
    fn ascent_recedes_from_coast_into_matching_asteroid_backdrop() {
        let outgoing = capture(11 * 4150 + 3750, 11, None, 40);
        let entry = orbital_capture(11, 3750, Some(0), 40);
        assert_eq!(
            outgoing.0.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(),
            entry.0.iter().map(|f| (f.0, f.1)).collect::<Vec<_>>(),
        );
        for tick in 0..400 {
            for camera in [24, 40, 56] {
                let scene = orbital_capture(11, 3750 + tick, Some(tick), camera);
                assert!(scene.0.len() <= 80, "ascent tick {tick}");
                let mut renderer = crate::render::Renderer::new();
                renderer.begin(sky_color(11, Some((12, tick))));
                for &(p, color, flags) in &scene.0 {
                    renderer.triangle(p[0], p[1], p[2], color, flags);
                }
                assert_eq!(renderer.dropped, 0);
                assert!(renderer.triangle_count <= 96, "ascent tick {tick}");
            }
        }
        assert_eq!(sky_color(11, Some((12, 0))), SKY_COLORS[11]);
        assert_eq!(sky_color(11, Some((12, 180))), 0);
        assert_eq!(
            pixels(&orbital_capture(11, 3999, Some(249), 40)),
            pixels(&orbital_capture(11, 4000, Some(250), 40)),
        );
        assert!(pixels(&orbital_capture(11, 4050, Some(300), 40)).contains(&14));
        assert_eq!(
            pixels(&orbital_capture(11, 4149, Some(399), 40)),
            pixels(&orbital_capture(12, 65535, None, 40)),
        );
        // At terrain retirement every surviving vertex has passed below the
        // visible viewport, so removing its raw records cannot pop a silhouette.
        let mut land = Capture::default();
        let context = Decoration {
            scene_ticks: 3999,
            fraction: 0,
            elapsed: 249,
            camera_y: 24,
            stage: 11,
            info: STAGE_INFOS[11],
            ground_color: GROUND_COLORS[11],
            legacy: false,
        };
        super::land(&mut land, &context, 249 * 24);
        assert!(land.0.iter().all(|f| f
            .0
            .iter()
            .all(|&p| p.z < 32 || crate::projection::project(p).1 >= 200)));
    }
}
