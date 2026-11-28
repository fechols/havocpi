//! Stable far-to-near depth sorting.

use super::Triangle;

/// Far to near; ties keep their authored order.
pub(super) fn depth_sort(triangles: &mut [Triangle]) {
    triangles.sort_by(|a, b| b.depth.total_cmp(&a.depth));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorting_is_far_to_near_and_stable() {
        let mut triangles: Vec<Triangle> = [5.0, 7.5, 5.0, -1.0, 7.5, 100.25]
            .iter()
            .enumerate()
            .map(|(i, &depth)| Triangle { x: [0.0; 3], y: [0.0; 3], depth, color: 0, reserved: i as u8 })
            .collect();
        depth_sort(&mut triangles);
        let order: Vec<u8> = triangles.iter().map(|t| t.reserved).collect();
        assert_eq!(order, [5, 1, 4, 0, 2, 3]);
    }
}
