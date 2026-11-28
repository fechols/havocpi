// The 3D world's constants for one frame (gpu/world.rs `WorldUbo`, std140).
//   proj: clip.x = proj.x * x + proj.z * z, clip.y = proj.y * y + proj.w * z, clip.w = z: the picture's
//         projection (image pixel = centre + (x, -y) * scale / z) in clip space.
//   depth: x the near plane (depth = near / z, reversed: 1 at the near plane, 0 at infinity), y what a
//          shadowed pixel keeps of its colour, z the depth bias of a face's order within its model, w the
//          constant depth bias of a shadow comparison (in light depth, 0..1).
//   sun: toward the sun (xyz).
//   splits: the depth each of the three cascades reaches (xyz).
//   texel: a shadow texel's size in world units, per cascade (xyz).
//   backdrop: xyz how far the backdrop has moved since its shadow map was drawn, w its texel size.
//   light: camera space to each shadow map's clip space (x, y -1..1; z 0..1, 0 nearest the sun): the
//          cascades, then the backdrop's (3). Map 0 is the 2048 x 2048 array (`shadows`), maps 1, 2
//          and 3 layers 0, 1 and 2 of the 1024 x 1024 one (`far_shadows`).
layout(std140, set = 0, binding = 0) uniform World {
    vec4 proj;
    vec4 depth;
    vec4 sun;
    vec4 splits;
    vec4 texel;
    vec4 backdrop;
    mat4 light[4];
} w;

const uint WORLD_UNSHADOWED = 1u;
const uint WORLD_CAST_ONLY = 2u;
const uint WORLD_BACKDROP = 4u;
const int BACKDROP_MAP = 3;
