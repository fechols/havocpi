// The Monitor tier's per-frame constants (crates/ihd-crt/src/monitor_rt.rs `MonGlobals`, std140: vec4s).
// Included by the mon_* passes that read them; `tools/shaders.py` records its checksum in the manifest.
layout(std140, set = 0, binding = 0) uniform MonGlobals {
    vec4 picture;      // the picture rectangle, window pixels: origin, size
    vec4 frame;        // scan-out width (scan pixels), lines, the signal's width (texels), the field's height
    vec4 tube;         // curvature, the face's half-width, the view's scale, the raster's size
    vec4 raster;       // pincushion, linearity, keystone, the raster's size grown by breathing
    vec4 yoke;         // cos(tilt), sin(tilt), tilt, hum
    vec4 edge;         // the deflection at the face's edges (x, y), convergence, time (s)
    vec4 spot;         // spot size, mask strength (faded), mask pitch (window pixels), halation
    vec4 taps[2];      // the amplifier's weights (up to six), the first scan pixel's offset, their count
    vec4 out_;         // headroom, the fit's peak, reflection, the output's scale
    vec4 misc;         // window pixels per face unit, noise, dither (code steps), the field's width
    vec4 span;         // the field's reach in raster units, unused, the window's size (pixels)
    uvec4 seed;        // the frame's seed, HDR10 (1), the card's width and lines
    vec4 to_output[3]; // linear sRGB light to the output's primaries (rows)
} m;
