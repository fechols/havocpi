#version 450
// The "Off" tier: the card's frame and nothing else. Nearest sampling of the frame (scan pixels: each
// wide image pixel is two of them, the overlay one), scaled into the picture rectangle; the rest of the
// window is black. Outputs the frame's bytes unchanged (UNORM swapchain), so a picture of the frame's size
// is the card's frame byte for byte (the golden hashes are taken of it).
layout(set = 0, binding = 0) uniform sampler2D card;
layout(push_constant) uniform Push {
    vec2 picture_origin; // window pixels
    vec2 picture_size;
    vec2 scan;           // the frame's size: scan_width, height
} pc;
layout(location = 0) out vec4 color;

void main() {
    vec2 p = (gl_FragCoord.xy - pc.picture_origin) / pc.picture_size;
    if (any(lessThan(p, vec2(0.0))) || any(greaterThanEqual(p, vec2(1.0)))) {
        color = vec4(0.0, 0.0, 0.0, 1.0);
        return;
    }
    ivec2 s = ivec2(floor(p * pc.scan));
    s = clamp(s, ivec2(0), ivec2(pc.scan) - 1);
    color = vec4(texelFetch(card, s, 0).rgb, 1.0);
}
