#version 450
#extension GL_GOOGLE_include_directive : require
#include "globals.glsl"
// The video path (decode.glsl) for a defocused spot: seven scan pixels each side.
const int RADIUS = 7;
#include "decode.glsl"
