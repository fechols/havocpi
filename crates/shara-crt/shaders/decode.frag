#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The video path (decode.glsl) for a spot as sharp as the default one: three scan pixels each side, beyond
// which a gun's weights are under 0.001 of its peak (model.rs `wide_video_path` says when).
const int RADIUS = 3;
#include "decode.glsl"
