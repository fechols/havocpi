#version 450
// One quad of a frame (shara_crt::frame::Quad), an instance of four corners: `rect` (x, y, width,
// height in picture pixels), `uv` (u0, v0, u1, v1 of its image) and its colour.
layout(location = 0) in vec4 rect;
layout(location = 1) in vec4 uv;
layout(location = 2) in vec4 rgba;
layout(push_constant) uniform Push {
    vec2 scale;  // 2 / the picture's size in pixels
} pc;
layout(location = 0) out vec2 v_uv;
layout(location = 1) flat out vec4 v_rgba;

void main() {
    vec2 corner = vec2(float(gl_VertexIndex & 1), float(gl_VertexIndex >> 1));
    gl_Position = vec4((rect.xy + corner * rect.zw) * pc.scale - 1.0, 0.0, 1.0);
    v_uv = mix(uv.xy, uv.zw, corner);
    v_rgba = rgba;
}
