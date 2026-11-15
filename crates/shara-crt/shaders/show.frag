#version 450
// The composite pass of a flat, maskless tube: the beam pass's field, which holds the display's code,
// stretched over the picture rectangle (the pass's viewport; the bezel is the pass's clear). The same
// picture as composite.frag draws then, without its arithmetic per window pixel.
layout(set = 1, binding = 0) uniform sampler2D field;
layout(location = 0) in vec2 uv;
layout(location = 0) out vec4 color;

void main() { color = vec4(texture(field, uv).rgb, 1.0); }
