#version 450
// One pixel of a quad: its image (a white texel for a plain fill) times its colour, mixed over the
// picture by the colour's alpha.
layout(set = 0, binding = 0) uniform sampler2D image;
layout(location = 0) in vec2 v_uv;
layout(location = 1) flat in vec4 v_rgba;
layout(location = 0) out vec4 color;

void main() {
    color = texture(image, v_uv) * v_rgba;
}
