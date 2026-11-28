//! A small, distant orbital rock uses its original six-vertex silhouette.
//! Close rocks add raised mineral facets; both share the same bounds and pivot.

use crate::assets::{AssetBank, ROCK};

pub(crate) static COARSE_FACES: [[u8; 4]; 8] = [
    [0, 1, 3, 12],
    [0, 3, 2, 15],
    [0, 4, 1, 11],
    [0, 2, 4, 11],
    [1, 5, 3, 12],
    [3, 5, 2, 15],
    [1, 4, 5, 11],
    [2, 5, 4, 11],
];

#[inline(always)]
pub(crate) fn coarse(bank: &AssetBank<'_>, id: u8, z: f32, half: bool) -> bool {
    id == ROCK && bank.vertex_count(id) == 12 && z >= if half { 160.0 } else { 320.0 } && !crate::detail::full()
}


// Decode native mesh metadata once in resident code. This keeps the detail
// selector out of the nearly full GEOMETRY overlay; the coarse table is also
// resident, so this helper never refers into a temporarily loaded overlay.
