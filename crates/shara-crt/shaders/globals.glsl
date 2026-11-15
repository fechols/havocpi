// The CRT model's per-frame constants (crates/shara-crt/src/model.rs `Globals`, std140). Included by every
// CRT pass; `tools/shaders.py` records its checksum in the manifest.
layout(std140, set = 0, binding = 0) uniform Globals {
    vec2 picture_origin;   // window pixels
    vec2 picture_size;
    vec2 scan;             // scan_width, lines
    vec2 picture_mm;       // active picture, mm
    vec2 field_size;       // the beam pass's target, pixels
    uint aspect;           // scan clocks per image pixel
    uint lines;            // visible scanlines
    float spot_sigma_mm;   // low-current spot sigma after focus
    float spot_bloom_k;
    float spot_focus_k;
    float amp_sigma_px;    // horizontal blur (amplifier + spot) in scan pixels
    float gamma;
    float brightness;
    float contrast;
    float lut_range;      // the share that 1.0 in the beam's weight table stands for (model.rs)
    vec2 convergence_mm;   // centre, edge (red left of green at the right edge, blue right)
    vec2 mask_pitch_mm;    // triad column pitch, hole pitch
    float mask_dot_mm;
    float mask_strength;
    float mask_mean;
    float glow_energy;
    float glow_sigma_px;   // in glow-texture pixels
    float vignette;
    float curvature;
    float exposure;        // light 1.0 in units of the output's peak, before the shoulder
    float pq_scale;        // HDR10 only: the output's peak in units of 10000 nits
    float emission;        // weight of this frame's light on this host refresh
    vec2 glow_uv;          // the picture's extent in the glow image (its last texels may reach past it)
    vec4 p22_to_output[3]; // rows: P22 light to the output's primaries (sRGB or BT.2020)
    vec4 mask_table;       // mask_lut.frag's table: periods across the picture (xy), what a texel's 1.0
                           // adds to a gun's light at this mask strength (z), one over its peak share (w)
} g;

// The first of the four scanlines whose spots reach the beam pass's pixel row at gl_FragCoord.y `fy`: the
// two nearest lines and one beyond each. beam_lut.frag tabulates their weights and beam.frag reads them,
// so both take the row's lines from this one expression (the small bias keeps a row that sits exactly on a
// line's centre, as every row of a 540-line field does, on one side for both).
int first_line(float fy) { return int(floor(fy / g.field_size.y * float(g.lines) - 0.499)) - 1; }

// Columns of one block of the beam's weight table (four blocks side by side), spanning the focus loss
// from the centre (0) to the corners (1).
const float LUT_COLUMNS = 32.0;

// The sRGB output's code table (tone_lut.frag): its texels, and the light, in units of the output's peak,
// its last one stands for (the shoulder is within 0.0001 of the peak from 2.3).
const float TONE_SIZE = 4096.0;
const float TONE_MAX = 2.5;

// The shadow mask's table (mask_lut.frag): texels across one period of the lattice.
const vec2 MASK_SIZE = vec2(64.0, 32.0);
