// Included inside render::tests; no test-only public game API is needed.

/// A command with positive screen area (the orientation the projector keeps),
/// swapping two corners when the authored winding is reversed. The sign is
/// taken in f64 so near-degenerate fixtures are oriented correctly.
fn fixture_triangle(mut x: [f32; 3], mut y: [f32; 3]) -> Triangle {
    let (x64, y64) = (x.map(f64::from), y.map(f64::from));
    let area = (x64[1] - x64[0]) * (y64[2] - y64[0]) - (y64[1] - y64[0]) * (x64[2] - x64[0]);
    if area < 0.0 {
        x.swap(1, 2);
        y.swap(1, 2);
    }
    Triangle {
        x,
        y,
        depth: 100.0,
        color: 7,
        reserved: 0,
    }
}

fn next_random(random: &mut u32) -> u32 {
    *random = random.wrapping_mul(1664525).wrapping_add(1013904223);
    *random >> 8
}

fn each_raster_fixture(mut visit: impl FnMut(Triangle)) {
    let authored: [([f32; 3], [f32; 3]); 26] = [
        ([0.0, 160.0, 0.0], [0.0, 0.0, 200.0]),
        ([160.0, 160.0, 0.0], [0.0, 200.0, 200.0]),
        ([-8191.0, 8191.0, 0.0], [-8191.0, 8191.0, 100.0]),
        ([-8191.0, 8191.0, 8191.0], [-8191.0, -8191.0, 8191.0]),
        ([-8191.0, 8191.0, -8191.0], [8191.0, -8191.0, -8191.0]),
        ([0.0, 159.0, 80.0], [-8191.0, 8191.0, 100.0]),
        ([0.0, 1.0, 0.0], [0.0, 200.0, 200.0]),
        ([159.0, 160.0, 160.0], [0.0, 0.0, 200.0]),
        ([20.0, 80.0, 130.0], [0.0, 8.0, 200.0]),
        ([20.0, 80.0, 130.0], [-7.0, 0.0, 8.0]),
        ([20.0, 80.0, 130.0], [191.0, 192.0, 200.0]),
        ([20.0, 80.0, 130.0], [192.0, 200.0, 201.0]),
        ([0.0, 160.0, 80.0], [0.0, 1.0, 0.0]),
        ([0.0, 160.0, 80.0], [199.0, 200.0, 200.0]),
        ([20.0, 80.0, 130.0], [-100.0, -50.0, -1.0]),
        ([20.0, 80.0, 130.0], [200.0, 201.0, 300.0]),
        ([81.0, 80.0, 80.0], [-8191.0, -8190.0, 8191.0]),
        ([-8191.0, 8191.0, 8190.0], [0.0, 1.0, 200.0]),
        // Sub-pixel corners: on pixel centres, just either side of them, and
        // edges that pass exactly through rows of pixel centres.
        ([0.5, 159.5, 80.25], [0.5, 0.5, 199.5]),
        ([10.49, 10.51, 150.0], [3.5, 196.5, 100.0]),
        ([0.5, 100.5, 0.5], [0.5, 100.5, 200.5]),
        ([79.999, 80.001, 80.0], [-0.25, -0.25, 200.25]),
        ([33.3, 120.7, 64.1], [7.49, 8.51, 15.5]),
        ([-0.5, 160.5, 80.5], [12.5, 12.5, 12.75]),
        ([1e5, -1e5, 80.0], [-3.75, -3.75, 1e4]),
        ([40.125, 40.125, 41.875], [-1e6, 1e6, 0.0]),
    ];
    for (x, y) in authored {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            visit(fixture_triangle(order.map(|i| x[i]), order.map(|i| y[i])));
        }
    }
    let mut random = 0xc903_24abu32;
    for case in 0..1200 {
        let mut x = [0.0; 3];
        let mut y = [0.0; 3];
        for corner in 0..3 {
            let (rx, ry) = (next_random(&mut random), next_random(&mut random));
            (x[corner], y[corner]) = match case % 4 {
                // Far off-screen integer corners.
                0 => ((rx % 16383) as f32 - 8191.0, (ry % 16383) as f32 - 8191.0),
                // Integer corners around the picture.
                1 => ((rx % 400) as f32 - 120.0, (ry % 400) as f32 - 100.0),
                // 1/256-pixel corners around the picture.
                2 => (
                    (rx % 102_400) as f32 / 256.0 - 120.0,
                    (ry % 102_400) as f32 / 256.0 - 100.0,
                ),
                // Arbitrary fractions far off-screen.
                _ => (
                    (rx % 0x40_0000) as f32 / 256.0 - 8191.0,
                    (ry % 0x40_0000) as f32 / 256.0 - 8191.0,
                ),
            };
        }
        visit(fixture_triangle(x, y));
    }
}

/// Independent f64 oracle: intersect every edge with the exact row centre,
/// and cover the pixels whose centres lie in [left, right).
fn oracle_span(triangle: &Triangle, row: usize) -> Option<(i64, i64)> {
    let centre = row as f64 + 0.5;
    let mut xs = [0f64; 3];
    let mut count = 0;
    for edge in 0..3 {
        let next = (edge + 1) % 3;
        let mut a = (triangle.x[edge] as f64, triangle.y[edge] as f64);
        let mut b = (triangle.x[next] as f64, triangle.y[next] as f64);
        if a.1 > b.1 {
            core::mem::swap(&mut a, &mut b);
        }
        if centre >= a.1 && centre < b.1 {
            xs[count] = a.0 + (b.0 - a.0) * (centre - a.1) / (b.1 - a.1);
            count += 1;
        }
    }
    if count < 2 {
        return None;
    }
    let left = xs[..count].iter().copied().fold(f64::INFINITY, f64::min);
    let right = xs[..count].iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let column = |x: f64| ((x - 0.5).ceil().clamp(0.0, WIDTH as f64)) as i64;
    Some((column(left), column(right)))
}

/// Rasterize one triangle through the arbitrary-band reference and return
/// each row's painted [first, end), which must be a single run.
fn painted_rows(triangle: Triangle) -> [Option<(i64, i64)>; HEIGHT] {
    let mut renderer = Renderer::new();
    renderer.triangles[0] = triangle;
    renderer.triangle_count = 1;
    let mut rows = [None; HEIGHT];
    for band in 0..25u8 {
        let mut pixels = [0; BAND_PIXELS];
        renderer.render_band(band, &mut pixels);
        for row in 0..BAND_HEIGHT {
            let line = &pixels[row * WIDTH..(row + 1) * WIDTH];
            let Some(first) = line.iter().position(|&p| p != 0) else {
                continue;
            };
            let end = WIDTH - line.iter().rev().position(|&p| p != 0).unwrap();
            assert!(line[first..end].iter().all(|&p| p == 7), "one run per row");
            rows[band as usize * 8 + row] = Some((first as i64, end as i64));
        }
    }
    rows
}

#[test]
fn f32_spans_stay_within_one_pixel_of_an_exact_oracle() {
    let mut exact = 0usize;
    let mut total = 0usize;
    each_raster_fixture(|triangle| {
        let painted = painted_rows(triangle);
        for row in 0..HEIGHT {
            let oracle = oracle_span(&triangle, row);
            match (painted[row], oracle) {
                (Some(actual), Some(expected)) => {
                    total += 1;
                    exact += usize::from(actual == expected);
                    assert!(
                        (actual.0 - expected.0).abs() <= 1 && (actual.1 - expected.1).abs() <= 1,
                        "x{:?} y{:?} row{row}: {actual:?} vs {expected:?}",
                        triangle.x,
                        triangle.y
                    );
                }
                (Some(actual), None) => panic!(
                    "x{:?} y{:?} row{row}: painted {actual:?} outside the triangle",
                    triangle.x, triangle.y
                ),
                (None, Some(expected)) => assert!(
                    expected.1 - expected.0 <= 1,
                    "x{:?} y{:?} row{row}: missed {expected:?}",
                    triangle.x,
                    triangle.y
                ),
                (None, None) => {}
            }
        }
    });
    // Rounding may move an endpoint only when the edge passes within float
    // error of a pixel centre: almost every span is exact.
    assert!(total > 50_000, "fixtures must reach the picture ({total} spans)");
    assert!(exact * 100 >= total * 99, "{exact} of {total} spans exact");
}

/// Triangles that stress the edge arithmetic: one corner far above or below
/// the picture (as a vertex just past the near plane projects), or a nearly
/// horizontal edge across the picture.
fn each_extreme_fixture(mut visit: impl FnMut(Triangle)) {
    let mut random = 0x7a11_e0f5u32;
    let unit = |random: &mut u32| (next_random(random) % 65536) as f32 / 65536.0;
    for case in 0..2000 {
        let mut x = [0.0f32; 3];
        let mut y = [0.0f32; 3];
        for corner in 0..3 {
            x[corner] = unit(&mut random) * 200.0 - 20.0;
            y[corner] = unit(&mut random) * 220.0 - 10.0;
        }
        if case % 2 == 0 {
            // A far corner: 1e4 to 1e6 rows away, up to 1e5 columns out.
            let far = 10f32.powf(4.0 + 2.0 * unit(&mut random));
            y[0] = if case % 4 == 0 { -far } else { 200.0 + far };
            x[0] = (unit(&mut random) - 0.5) * 2e5 * unit(&mut random);
        } else {
            // A shallow edge, 1e-4 to 1e-1 rows over the whole picture width,
            // crossing a row centre.
            let rise = 10f32.powf(-4.0 + 3.0 * unit(&mut random));
            let centre = (next_random(&mut random) % 200) as f32 + 0.5;
            x[0] = -40.0 + unit(&mut random) * 30.0;
            x[1] = 170.0 + unit(&mut random) * 30.0;
            y[0] = centre - unit(&mut random) * rise;
            y[1] = y[0] + rise;
            if case % 4 == 3 {
                x.swap(0, 1);
            }
        }
        visit(fixture_triangle(x, y));
    }
}

/// The exact x where the triangle's edges cross a row centre, in f64.
fn oracle_edges(triangle: &Triangle, row: usize) -> std::vec::Vec<f64> {
    let centre = row as f64 + 0.5;
    let mut xs = std::vec::Vec::new();
    for edge in 0..3 {
        let next = (edge + 1) % 3;
        let mut a = (triangle.x[edge] as f64, triangle.y[edge] as f64);
        let mut b = (triangle.x[next] as f64, triangle.y[next] as f64);
        if a.1 > b.1 {
            core::mem::swap(&mut a, &mut b);
        }
        if centre >= a.1 && centre < b.1 {
            xs.push(a.0 + (b.0 - a.0) * (centre - a.1) / (b.1 - a.1));
        }
    }
    xs
}

#[test]
fn far_corners_and_shallow_edges_match_the_oracle_exactly() {
    let mut checked = 0usize;
    each_extreme_fixture(|triangle| {
        let painted = painted_rows(triangle);
        for row in 0..HEIGHT {
            // Allow a pixel only where an edge passes within float error
            // (a hundredth of a pixel) of a pixel centre.
            let edges = oracle_edges(&triangle, row);
            let near_centre = edges.iter().any(|x| ((x - 0.5) - (x - 0.5).round()).abs() < 1e-2);
            let oracle = oracle_span(&triangle, row);
            if near_centre {
                continue;
            }
            checked += 1;
            let empty = |span: Option<(i64, i64)>| span.filter(|s| s.0 < s.1);
            assert_eq!(
                empty(painted[row]),
                empty(oracle),
                "x{:?} y{:?} row{row}",
                triangle.x,
                triangle.y
            );
        }
    });
    assert!(checked > 100_000, "fixtures must reach the picture ({checked} rows)");
}

/// How many of the given triangles cover each pixel, each rasterized alone
/// through the persistent band pass.
fn coverage_counts(triangles: &[Triangle]) -> std::vec::Vec<[u8; WIDTH]> {
    let mut counts = std::vec![[0u8; WIDTH]; HEIGHT];
    for &triangle in triangles {
        let mut renderer = Renderer::new();
        renderer.triangles[0] = triangle;
        renderer.triangle_count = 1;
        let mut pass = renderer.raster_pass().unwrap();
        for band in 0..25usize {
            let mut pixels = [0; BAND_PIXELS];
            pass.next_band(&mut pixels, true);
            for (i, &pixel) in pixels.iter().enumerate() {
                counts[band * 8 + i / WIDTH][i % WIDTH] += u8::from(pixel != 0);
            }
        }
    }
    counts
}

/// Every pixel whose centre lies in [left, right) x [top, bottom) is covered
/// exactly once, and nothing else is covered.
fn assert_exact_cover(triangles: &[Triangle], (left, right): (f32, f32), (top, bottom): (f32, f32)) {
    let counts = coverage_counts(triangles);
    for (y, row) in counts.iter().enumerate() {
        for (x, &count) in row.iter().enumerate() {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            let inside = cx >= left && cx < right && cy >= top && cy < bottom;
            assert_eq!(
                count,
                u8::from(inside),
                "pixel {x},{y} of [{left}, {right}) x [{top}, {bottom}): {triangles:?}"
            );
        }
    }
}

#[test]
fn shared_edges_cover_tessellations_without_gaps_or_double_ownership() {
    for (left, right) in [(17.0, 143.0), (17.5, 142.5), (16.75, 143.3), (-20.25, 180.6)] {
        for top in [0.0, 1.0, 7.0, 8.0, 9.0, 99.0, 0.5, 7.49, 8.51, -3.2] {
            for bottom in [101.0, 191.0, 192.0, 199.0, 200.0, 150.5, 199.99, 230.7] {
                for diagonal in [false, true] {
                    let pair = if diagonal {
                        [
                            fixture_triangle([left, right, right], [top, top, bottom]),
                            fixture_triangle([left, right, left], [top, bottom, bottom]),
                        ]
                    } else {
                        [
                            fixture_triangle([left, right, left], [top, top, bottom]),
                            fixture_triangle([right, right, left], [top, bottom, bottom]),
                        ]
                    };
                    assert_exact_cover(&pair, (left, right), (top, bottom));
                }
            }
        }
    }
}

#[test]
fn jittered_meshes_cover_their_rectangle_exactly_once() {
    // A grid of cells split along alternating diagonals, with interior
    // corners moved by sub-pixel and multi-pixel amounts (at most a fifth of a
    // cell, so every quad stays convex): every shared edge is a long edge in
    // some triangles and a short edge in others.
    const COLUMNS: usize = 6;
    const ROWS: usize = 5;
    let mut random = 0x5eed_0f32u32;
    for (left, right, top, bottom) in [
        (10.0f32, 150.0f32, 6.0f32, 194.0f32),
        (12.3, 147.7, 0.5, 199.5),
        (-50.25, 210.5, -30.75, 230.25),
        (40.0, 41.75, 3.5, 196.5),
    ] {
        for _ in 0..12 {
            let mut corners = [[(0.0f32, 0.0f32); COLUMNS + 1]; ROWS + 1];
            for (j, line) in corners.iter_mut().enumerate() {
                for (i, corner) in line.iter_mut().enumerate() {
                    let cell_x = (right - left) / COLUMNS as f32;
                    let cell_y = (bottom - top) / ROWS as f32;
                    let mut jitter = |extent: f32| {
                        (next_random(&mut random) % 1024) as f32 / 1024.0 * extent * 0.4 - extent * 0.2
                    };
                    let mut x = left + cell_x * i as f32;
                    let mut y = top + cell_y * j as f32;
                    // Boundary corners only slide along the boundary.
                    if i != 0 && i != COLUMNS {
                        x += jitter(cell_x);
                    }
                    if j != 0 && j != ROWS {
                        y += jitter(cell_y);
                    }
                    if i == COLUMNS {
                        x = right;
                    }
                    if j == ROWS {
                        y = bottom;
                    }
                    *corner = (x, y);
                }
            }
            let mut triangles = std::vec::Vec::new();
            for j in 0..ROWS {
                for i in 0..COLUMNS {
                    let [p00, p10] = [corners[j][i], corners[j][i + 1]];
                    let [p01, p11] = [corners[j + 1][i], corners[j + 1][i + 1]];
                    let halves = if (i + j) % 2 == 0 {
                        [[p00, p10, p11], [p00, p11, p01]]
                    } else {
                        [[p00, p10, p01], [p10, p11, p01]]
                    };
                    for half in halves {
                        triangles.push(fixture_triangle(half.map(|p| p.0), half.map(|p| p.1)));
                    }
                }
            }
            assert_exact_cover(&triangles, (left, right), (top, bottom));
        }
    }
}

#[test]
fn persistent_raster_matches_arbitrary_band_reference_and_restarts() {
    let mut random = 0x0915_ba74u32;
    for count in [0, 1, 51, 256, 3] {
        let mut renderer = Renderer::new();
        for index in 0..count {
            let mut x = [0.0; 3];
            let mut y = [0.0; 3];
            for corner in 0..3 {
                let (rx, ry) = (next_random(&mut random), next_random(&mut random));
                // Alternate whole and 1/256-pixel corners.
                let scale = if index % 2 == 0 { 1.0 } else { 256.0 };
                x[corner] = (rx % (16383 * scale as u32)) as f32 / scale - 8191.0;
                y[corner] = (ry % (16383 * scale as u32)) as f32 / scale - 8191.0;
            }
            let mut triangle = fixture_triangle(x, y);
            triangle.color = (index % 15 + 1) as u8;
            renderer.triangles[index] = triangle;
        }
        renderer.triangle_count = count as u16;
        let mut expected = [[0; BAND_PIXELS]; 25];
        for band in (0..25).rev() {
            renderer.render_band(band, &mut expected[band as usize]);
        }
        {
            let mut pass = renderer.raster_pass().unwrap();
            let mut actual = [0; BAND_PIXELS];
            for band in 0..25 {
                let paint = band % 3 != 1;
                actual.fill(0xa5);
                assert_eq!(pass.next_band(&mut actual, paint), Some(band));
                if paint {
                    assert_eq!(actual, expected[band as usize], "count{count} band{band}");
                } else {
                    assert_eq!(actual, [0xa5; BAND_PIXELS]);
                }
            }
            actual.fill(0xa5);
            assert_eq!(pass.next_band(&mut actual, true), None);
            assert_eq!(actual, [0xa5; BAND_PIXELS]);
        }
        assert!(renderer.raster_pass().is_none());
        renderer.begin(6);
        let mut pass = renderer.raster_pass().unwrap();
        let mut pixels = [0; BAND_PIXELS];
        for band in 0..25 {
            assert_eq!(pass.next_band(&mut pixels, true), Some(band));
            assert_eq!(pixels, [6; BAND_PIXELS]);
        }
    }
}

#[test]
fn near_intersections_are_independent_of_winding() {
    let points = [
        Vec3::new(-32768.0, 32767.0, -32768.0),
        Vec3::new(-17.0, 31.0, 3.0),
        Vec3::new(3.25, -0.125, 7.999),
        Vec3::new(-0.3, 1e4, 1e-3),
    ];
    let others = [
        Vec3::new(32767.0, -32768.0, 32767.0),
        Vec3::new(71.0, -19.0, 33.0),
        Vec3::new(-5.5, 2.75, 8.001),
        Vec3::new(1e5, -0.7, 123.456),
    ];
    for a in points {
        for b in others {
            let forward = near_intersection(a, b);
            assert_eq!(forward, near_intersection(b, a), "{a:?} {b:?}");
            assert_eq!(forward.z, NEAR);
            let t = (NEAR - a.z) / (b.z - a.z);
            crate::assert_vec_near!(forward, a + (b - a) * t, 1e-3 * (1.0 + (b - a).x.abs().max((b - a).y.abs())));
        }
    }
}
